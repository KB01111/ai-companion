import test from "node:test";
import assert from "node:assert/strict";
import { generateKeyPair, SignJWT, createRemoteJWKSet, customFetch, exportJWK } from "jose";
import { createGateway } from "../src/worker.js";

const { privateKey, publicKey } = await generateKeyPair("RS256");
const env = {
  GOOGLE_CLIENT_ID: "desktop.apps.googleusercontent.com",
  ALLOWED_EMAILS: "kevinjbridgelal@gmail.com",
  GITHUB_TOKEN: "github-secret",
  RELEASE_CHANNEL: "preview",
};
const now = Math.floor(Date.now() / 1000);
async function token(overrides = {}, key = privateKey) {
  return new SignJWT({
    iss: "https://accounts.google.com",
    aud: env.GOOGLE_CLIENT_ID,
    sub: "google-user",
    email: "kevinjbridgelal@gmail.com",
    email_verified: true,
    iat: now,
    exp: now + 3600,
    ...overrides,
  })
    .setProtectedHeader({ alg: "RS256", kid: "fixture" })
    .sign(key);
}
async function request(path, options = {}) {
  const worker = createGateway({
    keyResolver: publicKey,
    fetch:
      options.fetch ??
      (() => {
        throw Error("Unexpected upstream");
      }),
  });
  const headers = options.unauthenticated
    ? {}
    : { Authorization: `Bearer ${await token(options.claims, options.key)}` };
  return worker.fetch(
    new Request(`https://updates.example${path}`, { headers }),
    options.env ?? env,
  );
}
test("every route requires authentication", async () => {
  for (const path of ["/session", "/updates/latest.json", "/downloads/123", "/unknown"]) {
    const response = await request(path, { unauthenticated: true });
    assert.equal(response.status, 401);
    assert.equal(response.headers.get("cache-control"), "private, no-store");
  }
});
test("session exposes only verified identity", async () => {
  const response = await request("/session");
  assert.equal(response.status, 200);
  assert.deepEqual(await response.json(), {
    email: "kevinjbridgelal@gmail.com",
    sub: "google-user",
    expiresAt: now + 3600,
  });
});
test("rejects invalid Google claims and missing configuration", async () => {
  for (const claims of [
    { iss: "evil" },
    { aud: "other" },
    { exp: now - 1 },
    { iat: now + 60 },
    { iat: now - 7200 },
    { iat: undefined },
    { exp: undefined },
    { sub: "" },
    { email_verified: "true" },
    { azp: "other" },
    { aud: [env.GOOGLE_CLIENT_ID, "other"] },
    { exp: now + 86400 },
  ]) {
    assert.equal((await request("/session", { claims })).status, 401, JSON.stringify(claims));
  }
  const { privateKey: wrongKey } = await generateKeyPair("RS256");
  assert.equal((await request("/session", { key: wrongKey })).status, 401);
  assert.equal((await request("/session", { env: { ...env, ALLOWED_EMAILS: "" } })).status, 503);
});

test("valid Google tokens for unapproved or unverified accounts return forbidden", async () => {
  for (const claims of [
    { email: "other@gmail.com" },
    { email: "KEVINJBRIDGELAL@gmail.com" },
    { email_verified: false },
  ]) {
    const response = await request("/session", { claims });
    assert.equal(response.status, 403);
    assert.equal(response.headers.get("cache-control"), "private, no-store");
    assert.deepEqual(await response.json(), { error: "Account not allowed" });
  }
  assert.equal(
    (await request("/session", { claims: { email: "other@gmail.com", exp: now - 1 } })).status,
    401,
  );
});
test("supports Google issuer variant and rotating JWKS with real signatures", async () => {
  const second = await generateKeyPair("RS256");
  const jwk1 = { ...(await exportJWK(publicKey)), kid: "fixture", alg: "RS256" };
  const jwk2 = { ...(await exportJWK(second.publicKey)), kid: "rotated", alg: "RS256" };
  let keys = [jwk1],
    fetches = 0;
  const resolver = createRemoteJWKSet(new URL("https://www.googleapis.com/oauth2/v3/certs"), {
    cooldownDuration: 0,
    [customFetch]: async () => {
      fetches++;
      return Response.json({ keys });
    },
  });
  const worker = createGateway({ keyResolver: resolver });
  let response = await worker.fetch(
    new Request("https://updates.example/session", {
      headers: { authorization: `Bearer ${await token({ iss: "accounts.google.com" })}` },
    }),
    env,
  );
  assert.equal(response.status, 200);
  keys = [jwk2];
  const rotated = await new SignJWT({
    iss: "https://accounts.google.com",
    aud: env.GOOGLE_CLIENT_ID,
    sub: "user",
    email: env.ALLOWED_EMAILS,
    email_verified: true,
    iat: now,
    exp: now + 3600,
  })
    .setProtectedHeader({ alg: "RS256", kid: "rotated" })
    .sign(second.privateKey);
  response = await worker.fetch(
    new Request("https://updates.example/session", {
      headers: { authorization: `Bearer ${rotated}` },
    }),
    env,
  );
  assert.equal(response.status, 200);
  assert.equal(fetches, 2);
});

test("key-service transport failures return private 503 without granting access", async () => {
  for (const fetchKeys of [
    async () => {
      throw new DOMException("Timed out", "TimeoutError");
    },
    async () => {
      throw new TypeError("fetch failed");
    },
    async () => new Response("unavailable", { status: 503 }),
    async () => new Response("invalid JSON"),
  ]) {
    const resolver = createRemoteJWKSet(new URL("https://www.googleapis.com/oauth2/v3/certs"), {
      [customFetch]: fetchKeys,
    });
    const worker = createGateway({ keyResolver: resolver });
    const response = await worker.fetch(
      new Request("https://updates.example/session", {
        headers: { authorization: `Bearer ${await token()}` },
      }),
      env,
    );
    assert.equal(response.status, 503);
    assert.equal(response.headers.get("cache-control"), "private, no-store");
    assert.deepEqual(await response.json(), { error: "Identity service unavailable" });
  }
});

test("an unknown signing key remains unauthorized when the key service is healthy", async () => {
  const resolver = createRemoteJWKSet(new URL("https://www.googleapis.com/oauth2/v3/certs"), {
    [customFetch]: async () => Response.json({ keys: [] }),
  });
  const worker = createGateway({ keyResolver: resolver });
  const response = await worker.fetch(
    new Request("https://updates.example/session", {
      headers: { authorization: `Bearer ${await token()}` },
    }),
    env,
  );
  assert.equal(response.status, 401);
});

const version = "0.2.2";
const name = `Helios.AI_${version}_x64-setup.exe`;
const signature = Buffer.from(
  "untrusted comment: fixture\nRW" +
    "a".repeat(100) +
    "\ntrusted comment: version " +
    version +
    "\n" +
    "b".repeat(88) +
    "\n",
).toString("base64");
function fixtures(change = () => {}) {
  const release = {
    id: 10,
    tag_name: `v${version}`,
    draft: false,
    prerelease: true,
    assets: [
      { id: 100, name: "latest.json", size: 1024 },
      { id: 101, name, size: 5 },
      { id: 102, name: name + ".sig", size: signature.length },
    ],
  };
  const manifest = {
    version,
    pub_date: "2026-11-05T00:00:00Z",
    notes: "Private preview",
    platforms: {
      "windows-x86_64": {
        signature,
        url: `https://github.com/KB01111/ai-companion/releases/download/v${version}/${encodeURIComponent(name)}`,
      },
    },
  };
  change(release, manifest);
  const calls = [];
  return {
    calls,
    fetch: async (url, init) => {
      calls.push({ url: String(url), init });
      if (String(url).endsWith("/releases?per_page=10")) return Response.json([release]);
      if (String(url).endsWith("/assets/100")) return Response.json(manifest);
      if (String(url).endsWith("/assets/102")) return new Response(signature);
      if (String(url).endsWith("/assets/101"))
        return new Response(null, {
          status: 302,
          headers: {
            location:
              "https://release-assets.githubusercontent.com/github-production-release-asset/1/installer?secret=signed",
          },
        });
      if (String(url).startsWith("https://release-assets.githubusercontent.com/"))
        return new Response(
          new ReadableStream({
            start(c) {
              c.enqueue(new TextEncoder().encode("bytes"));
              c.close();
            },
          }),
          { headers: { "content-length": "5" } },
        );
      throw Error("Unexpected URL " + url);
    },
  };
}
test("missing compatible signed release returns private 204", async () => {
  for (const mutate of [(r) => (r.assets = []), (r) => (r.draft = true), (r) => r.assets.pop()]) {
    const fixture = fixtures(mutate);
    const response = await request("/updates/latest.json", fixture);
    assert.equal(response.status, 204);
    assert.equal(response.headers.get("cache-control"), "private, no-store");
  }
  const fixture = fixtures();
  const base = fixture.fetch;
  fixture.fetch = (url, init) =>
    String(url).endsWith("/assets/100") ? new Response("invalid JSON") : base(url, init);
  assert.equal((await request("/updates/latest.json", fixture)).status, 204);
});
test("rewrites valid metadata to authenticated gateway asset path", async () => {
  const response = await request("/updates/latest.json", fixtures());
  assert.equal(response.status, 200);
  const manifest = await response.json();
  assert.equal(manifest.platforms["windows-x86_64"].url, "https://updates.example/downloads/101");
  assert.equal(manifest.platforms["windows-x86_64"].signature, signature);
});
test("rejects incompatible metadata, paths, signature and sizes", async () => {
  for (const mutate of [
    (r, m) => (m.version = "0.2.3"),
    (r, m) => (m.platforms["windows-x86_64"].url = "https://evil.example/file"),
    (r, m) => (m.platforms["windows-x86_64"].url += "?arbitrary=1"),
    (r, m) => (m.platforms["windows-x86_64"].signature = "different"),
    (r) => (r.assets[1].size = 2 ** 40),
    (r) => (r.assets[1].name = "Other.exe"),
    (r) => (r.assets[0].size = "1024"),
    (r, m) => (m.pub_date = "not-a-date"),
    (r, m) => (m.pub_date = "2026-11-05T00:00:00"),
    (r, m) => (m.pub_date = "2026-02-30T00:00:00Z"),
    (r, m) => (m.platforms.linux = { signature, url: "https://evil.example" }),
    // Malformed percent-escapes survive `new URL` but make decoding throw; skip, never crash.
    (r, m) => (m.platforms["windows-x86_64"].url += "%E0%A4%A"),
    (r, m) => (m.platforms["windows-x86_64"].url += "%"),
  ])
    assert.equal((await request("/updates/latest.json", fixtures(mutate))).status, 204);
});
test("a newer release with an undecodable download URL does not hide an older compatible one", async () => {
  const newer = "0.2.3";
  const newerName = `Helios.AI_${newer}_x64-setup.exe`;
  const broken = {
    id: 11,
    tag_name: `v${newer}`,
    draft: false,
    prerelease: true,
    assets: [
      { id: 200, name: "latest.json", size: 1024 },
      { id: 201, name: newerName, size: 5 },
      { id: 202, name: newerName + ".sig", size: signature.length },
    ],
  };
  const brokenManifest = {
    version: newer,
    pub_date: "2026-11-06T00:00:00Z",
    platforms: {
      "windows-x86_64": {
        signature,
        url: `https://github.com/KB01111/ai-companion/releases/download/v${newer}/Helios.AI_${newer}_x64-setup%E0%A4%A.exe`,
      },
    },
  };
  const fixture = fixtures();
  const base = fixture.fetch;
  fixture.fetch = async (url, init) => {
    if (String(url).endsWith("/releases?per_page=10")) {
      const releases = await (await base(url, init)).json();
      return Response.json([broken, ...releases]);
    }
    if (String(url).endsWith("/assets/200")) return Response.json(brokenManifest);
    return base(url, init);
  };
  const response = await request("/updates/latest.json", fixture);
  assert.equal(response.status, 200);
  const manifest = await response.json();
  assert.equal(manifest.version, version);
  assert.equal(manifest.platforms["windows-x86_64"].url, "https://updates.example/downloads/101");
  // The broken release's signature asset is never fetched: it was rejected on its metadata.
  assert.ok(fixture.calls.every((c) => !c.url.endsWith("/assets/202")));
});
test("streams only approved installer and strips credentials on CDN redirects", async () => {
  const fixture = fixtures();
  const response = await request("/downloads/101", fixture);
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("location"), null);
  assert.equal(response.headers.get("cache-control"), "private, no-store");
  assert.equal(await response.text(), "bytes");
  for (const { url, init } of fixture.calls) {
    const authorization = new Headers(init.headers).get("authorization");
    if (url.startsWith("https://api.github.com/"))
      assert.equal(authorization, "Bearer github-secret");
    else assert.equal(authorization, null);
    assert.equal(init.redirect, "manual");
  }
  for (const path of [
    "/downloads/999",
    "/downloads/102",
    "/downloads/00101",
    "/downloads/../999",
    "/downloads/101/extra",
  ]) {
    assert.equal((await request(path, fixtures())).status, 404, path);
  }
});
test("rejects non-allowlisted redirect hosts without fetching them", async () => {
  const fixture = fixtures();
  const base = fixture.fetch;
  fixture.fetch = (url, init) =>
    String(url).endsWith("/assets/101")
      ? new Response(null, { status: 302, headers: { location: "https://evil.example/steal" } })
      : base(url, init);
  assert.equal((await request("/downloads/101", fixture)).status, 502);
  assert.ok(fixture.calls.every((c) => !c.url.includes("evil.example")));
});
test("rejects malformed tokens, unsupported methods and absent service configuration", async () => {
  const worker = createGateway({ keyResolver: publicKey });
  for (const authorization of ["Basic credential", "Bearer malformed", "Bearer a.b.c"]) {
    const response = await worker.fetch(
      new Request("https://updates.example/session", { headers: { authorization } }),
      env,
    );
    assert.equal(response.status, 401);
    assert.equal(response.headers.get("access-control-allow-origin"), null);
  }
  const headers = { authorization: `Bearer ${await token()}` };
  assert.equal(
    (
      await worker.fetch(
        new Request("https://updates.example/session", { method: "POST", headers }),
        env,
      )
    ).status,
    405,
  );
  for (const missing of [
    { GITHUB_TOKEN: "" },
    { RELEASE_CHANNEL: "" },
    { RELEASE_CHANNEL: "arbitrary" },
  ])
    assert.equal(
      (await request("/updates/latest.json", { env: { ...env, ...missing } })).status,
      503,
    );
});
test("upstream failures, excessive metadata, unsafe redirects and truncated streams fail closed", async () => {
  assert.equal(
    (await request("/updates/latest.json", { fetch: async () => Response.json([]) })).status,
    204,
  );
  for (const fetch of [
    async () => new Response("failure", { status: 403 }),
    async () => new Response("x".repeat(512 * 1024 + 1)),
    async () =>
      new Response(null, {
        status: 302,
        headers: { location: "https://api.github.com/elsewhere" },
      }),
  ]) {
    assert.equal((await request("/updates/latest.json", { fetch })).status, 502);
  }
  const fixture = fixtures();
  const base = fixture.fetch;
  fixture.fetch = (url, init) =>
    String(url).startsWith("https://release-assets.githubusercontent.com/")
      ? new Response("four")
      : base(url, init);
  const response = await request("/downloads/101", fixture);
  assert.equal(response.status, 200);
  await assert.rejects(response.text(), /Incomplete installer/);
});

test("RELEASE_CHANNEL=stable ignores prereleases and selects the newest stable release", async () => {
  const stableEnv = { ...env, RELEASE_CHANNEL: "stable" };
  // Only a prerelease exists -> stable channel returns private 204.
  const prereleaseOnly = fixtures();
  const empty = await request("/updates/latest.json", { ...prereleaseOnly, env: stableEnv });
  assert.equal(empty.status, 204);
  assert.equal(empty.headers.get("cache-control"), "private, no-store");

  // Newer prerelease ahead of an older stable release -> stable channel selects the stable one.
  const stableVersion = "0.2.1";
  const stableName = `Helios.AI_${stableVersion}_x64-setup.exe`;
  const stableSig = Buffer.from(
    "untrusted comment: fixture\nRW" +
      "c".repeat(100) +
      "\ntrusted comment: version " +
      stableVersion +
      "\n" +
      "d".repeat(88) +
      "\n",
  ).toString("base64");
  const stableRelease = {
    id: 9,
    tag_name: `v${stableVersion}`,
    draft: false,
    prerelease: false,
    assets: [
      { id: 300, name: "latest.json", size: 1024 },
      { id: 301, name: stableName, size: 5 },
      { id: 302, name: stableName + ".sig", size: stableSig.length },
    ],
  };
  const stableManifest = {
    version: stableVersion,
    pub_date: "2026-11-04T00:00:00Z",
    notes: "Stable release",
    platforms: {
      "windows-x86_64": {
        signature: stableSig,
        url: `https://github.com/KB01111/ai-companion/releases/download/v${stableVersion}/${encodeURIComponent(stableName)}`,
      },
    },
  };
  const mixed = fixtures();
  const base = mixed.fetch;
  mixed.fetch = async (url, init) => {
    if (String(url).endsWith("/releases?per_page=10")) {
      const releases = await (await base(url, init)).json();
      return Response.json([...releases, stableRelease]);
    }
    if (String(url).endsWith("/assets/300")) return Response.json(stableManifest);
    if (String(url).endsWith("/assets/302")) return new Response(stableSig);
    return base(url, init);
  };
  const selected = await request("/updates/latest.json", { ...mixed, env: stableEnv });
  assert.equal(selected.status, 200);
  const manifest = await selected.json();
  assert.equal(manifest.version, stableVersion);
  assert.equal(manifest.platforms["windows-x86_64"].url, "https://updates.example/downloads/301");
  // The prerelease's manifest asset was never fetched on the stable channel.
  assert.ok(mixed.calls.every((c) => !c.url.endsWith("/assets/100")));
});
