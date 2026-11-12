import { createRemoteJWKSet, jwtVerify } from "jose";

const googleKeys = createRemoteJWKSet(new URL("https://www.googleapis.com/oauth2/v3/certs"), {
  timeoutDuration: 5000,
  cacheMaxAge: 600000,
});
const privateHeaders = {
  "cache-control": "private, no-store",
  "x-content-type-options": "nosniff",
};
const repository = "KB01111/ai-companion";
const api = `https://api.github.com/repos/${repository}`;
const maxInstaller = 512 * 1024 * 1024;
const validId = (id) => Number.isSafeInteger(id) && id > 0;
const cdnHosts = new Set(["release-assets.githubusercontent.com", "objects.githubusercontent.com"]);
class IdentityServiceUnavailable extends Error {}
function validDate(value) {
  if (typeof value !== "string") return false;
  const match =
    /^(\d{4})-(\d\d)-(\d\d)T([01]\d|2[0-3]):[0-5]\d:[0-5]\d(?:\.\d{1,9})?(?:Z|[+-](?:[01]\d|2[0-3]):[0-5]\d)$/.exec(
      value,
    );
  if (!match || !Number.isFinite(Date.parse(value))) return false;
  const [, year, month, day] = match.map(Number);
  const days = [
    31,
    year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0) ? 29 : 28,
    31,
    30,
    31,
    30,
    31,
    31,
    30,
    31,
    30,
    31,
  ];
  return month >= 1 && month <= 12 && day >= 1 && day <= days[month - 1];
}
function reply(status, body) {
  return new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: {
      ...privateHeaders,
      ...(body === undefined ? {} : { "content-type": "application/json" }),
    },
  });
}

async function boundedText(response, limit) {
  if (!response.body) throw Error("Missing body");
  const reader = response.body.getReader();
  const chunks = [];
  let size = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > limit) throw Error("Metadata too large");
      chunks.push(value);
    }
  } catch (error) {
    await reader.cancel().catch(() => {});
    throw error;
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
}

async function github(path, token, upstream, binary = false) {
  let url = new URL(api + path);
  for (let redirects = 0; redirects <= 3; redirects++) {
    const isApi = url.origin === "https://api.github.com";
    const response = await upstream(url.href, {
      method: "GET",
      redirect: "manual",
      signal: AbortSignal.timeout(30000),
      headers: isApi
        ? {
            authorization: `Bearer ${token}`,
            accept: binary ? "application/octet-stream" : "application/vnd.github+json",
            "x-github-api-version": "2022-11-28",
            "user-agent": "Helios-private-updates",
          }
        : { accept: "application/octet-stream" },
    });
    if ([301, 302, 303, 307, 308].includes(response.status)) {
      await response.body?.cancel();
      const next = new URL(response.headers.get("location") ?? "", url);
      if (
        !binary ||
        next.protocol !== "https:" ||
        !cdnHosts.has(next.hostname) ||
        next.port ||
        next.username ||
        next.password ||
        next.hash
      )
        throw Error("Unsafe asset redirect");
      url = next;
      continue;
    }
    if (response.status !== 200) {
      await response.body?.cancel();
      throw Error("GitHub unavailable");
    }
    return response;
  }
  throw Error("Too many redirects");
}

async function compatibleRelease(env, upstream) {
  const releases = JSON.parse(
    await boundedText(
      await github("/releases?per_page=10", env.GITHUB_TOKEN, upstream),
      512 * 1024,
    ),
  );
  if (!Array.isArray(releases) || releases.length > 10) throw Error("Invalid release list");
  for (const release of releases) {
    if (
      !release ||
      release.draft !== false ||
      typeof release.prerelease !== "boolean" ||
      (env.RELEASE_CHANNEL === "stable" && release.prerelease) ||
      !Array.isArray(release.assets) ||
      release.assets.length > 100
    )
      continue;
    const metadata = release.assets.filter((a) => a.name === "latest.json");
    if (
      metadata.length !== 1 ||
      !validId(metadata[0].id) ||
      !Number.isSafeInteger(metadata[0].size) ||
      metadata[0].size <= 0 ||
      metadata[0].size > 65536
    )
      continue;
    const manifestText = await boundedText(
      await github(`/releases/assets/${metadata[0].id}`, env.GITHUB_TOKEN, upstream, true),
      65536,
    );
    let manifest;
    try {
      manifest = JSON.parse(manifestText);
    } catch {
      continue;
    }
    const version = manifest?.version;
    if (
      typeof version !== "string" ||
      version.length > 80 ||
      !/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z]+(?:[.-][0-9A-Za-z]+)*)?$/.test(
        version,
      ) ||
      release.tag_name !== `v${version}`
    )
      continue;
    if (
      !validDate(manifest.pub_date) ||
      (manifest.notes !== undefined &&
        (typeof manifest.notes !== "string" || manifest.notes.length > 32768))
    )
      continue;
    if (!manifest.platforms || Object.keys(manifest.platforms).length !== 1) continue;
    const platform = manifest.platforms["windows-x86_64"];
    const name = `Helios.AI_${version}_x64-setup.exe`;
    const installers = release.assets.filter((a) => a.name === name);
    const signatures = release.assets.filter((a) => a.name === name + ".sig");
    if (installers.length !== 1 || signatures.length !== 1) continue;
    const installer = installers[0],
      sig = signatures[0];
    if (
      !validId(installer.id) ||
      !Number.isSafeInteger(installer.size) ||
      installer.size <= 0 ||
      installer.size > maxInstaller ||
      !validId(sig.id) ||
      !Number.isSafeInteger(sig.size) ||
      sig.size <= 0 ||
      sig.size > 8192 ||
      new Set([installer.id, sig.id, metadata[0].id]).size !== 3
    )
      continue;
    if (
      typeof platform?.signature !== "string" ||
      platform.signature.length > 8192 ||
      !/^[A-Za-z0-9+/]+={0,2}$/.test(platform.signature) ||
      platform.signature.length < 100 ||
      typeof platform.url !== "string"
    )
      continue;
    // Release metadata is untrusted input. `new URL` accepts malformed percent-escapes ("%E0%A4%A",
    // a trailing "%") that make decodeURIComponent throw; such a manifest is simply incompatible,
    // and must not abort the scan and hide every older, valid release behind a 502.
    let source, sourcePath;
    try {
      source = new URL(platform.url);
      sourcePath = decodeURIComponent(source.pathname);
    } catch {
      continue;
    }
    if (
      source.origin !== "https://github.com" ||
      source.username ||
      source.password ||
      source.search ||
      source.hash ||
      sourcePath !== `/${repository}/releases/download/v${version}/${name}`
    )
      continue;
    const actualSignature = (
      await boundedText(
        await github(`/releases/assets/${sig.id}`, env.GITHUB_TOKEN, upstream, true),
        8192,
      )
    ).trim();
    if (actualSignature !== platform.signature) continue;
    return {
      installer,
      manifest: {
        version,
        pub_date: manifest.pub_date,
        notes: manifest.notes ?? "",
        platforms: { "windows-x86_64": { signature: platform.signature, url: "" } },
      },
    };
  }
  return null;
}

function streamInstaller(response, asset) {
  const declared = response.headers.get("content-length");
  if (!response.body || (declared !== null && declared !== String(asset.size))) {
    response.body?.cancel();
    throw Error("Invalid installer size");
  }
  let size = 0;
  const body = response.body.pipeThrough(
    new TransformStream({
      transform(chunk, controller) {
        size += chunk.byteLength;
        if (size > asset.size) throw Error("Installer exceeds approved size");
        controller.enqueue(chunk);
      },
      flush() {
        if (size !== asset.size) throw Error("Incomplete installer");
      },
    }),
  );
  return new Response(body, {
    headers: {
      ...privateHeaders,
      "content-type": "application/octet-stream",
      "content-length": String(asset.size),
      "content-disposition": `attachment; filename="${asset.name}"`,
    },
  });
}

export function createGateway({
  keyResolver = googleKeys,
  fetch: upstream = globalThis.fetch,
} = {}) {
  const verificationKey =
    typeof keyResolver === "function"
      ? async (...args) => {
          try {
            return await keyResolver(...args);
          } catch (error) {
            if (error?.code === "ERR_JWKS_NO_MATCHING_KEY") throw error;
            throw new IdentityServiceUnavailable("Identity service unavailable");
          }
        }
      : keyResolver;
  return {
    async fetch(request, env) {
      const authorization = request.headers.get("authorization");
      if (
        !authorization ||
        !/^Bearer [A-Za-z0-9_.-]+$/.test(authorization) ||
        authorization.length > 16384
      )
        return reply(401, { error: "Sign in required" });
      // A missing allowlist denies access; the service cannot authorize additional accounts.
      if (
        !env.GOOGLE_CLIENT_ID?.endsWith(".apps.googleusercontent.com") ||
        env.ALLOWED_EMAILS !== "kevinjbridgelal@gmail.com"
      )
        return reply(503, { error: "Service configuration required" });
      let identity;
      try {
        const { payload } = await jwtVerify(authorization.slice(7), verificationKey, {
          algorithms: ["RS256"],
          issuer: ["https://accounts.google.com", "accounts.google.com"],
          audience: env.GOOGLE_CLIENT_ID,
          maxTokenAge: 3900,
          requiredClaims: ["exp", "iat", "sub", "email", "email_verified"],
        });
        if (
          typeof payload.sub !== "string" ||
          !payload.sub ||
          payload.sub.length > 255 ||
          typeof payload.email_verified !== "boolean" ||
          typeof payload.email !== "string" ||
          !payload.email ||
          !Number.isInteger(payload.exp) ||
          !Number.isInteger(payload.iat) ||
          payload.exp <= payload.iat ||
          payload.exp - payload.iat > 3900 ||
          (payload.azp !== undefined && payload.azp !== env.GOOGLE_CLIENT_ID) ||
          (Array.isArray(payload.aud) && payload.aud.length !== 1)
        )
          throw Error("Identity rejected");
        if (!payload.email_verified || payload.email !== env.ALLOWED_EMAILS)
          return reply(403, { error: "Account not allowed" });
        identity = { email: payload.email, sub: payload.sub, expiresAt: payload.exp };
      } catch (error) {
        if (error instanceof IdentityServiceUnavailable)
          return reply(503, { error: "Identity service unavailable" });
        return reply(401, { error: "Sign in required or account not allowed" });
      }
      if (request.method !== "GET") return reply(405, { error: "Method not allowed" });
      const url = new URL(request.url);
      if (url.pathname === "/session") return reply(200, identity);
      const download = /^\/downloads\/([1-9]\d{0,15})$/.exec(url.pathname);
      if (url.pathname !== "/updates/latest.json" && !download)
        return reply(404, { error: "Not found" });
      if (!env.GITHUB_TOKEN || !["stable", "preview"].includes(env.RELEASE_CHANNEL))
        return reply(503, { error: "Service configuration required" });
      try {
        const selected = await compatibleRelease(env, upstream);
        if (url.pathname === "/updates/latest.json") {
          if (!selected) return reply(204);
          selected.manifest.platforms["windows-x86_64"].url =
            `${url.origin}/downloads/${selected.installer.id}`;
          return reply(200, selected.manifest);
        }
        if (!selected || String(selected.installer.id) !== download[1])
          return reply(404, { error: "Asset unavailable" });
        return streamInstaller(
          await github(
            `/releases/assets/${selected.installer.id}`,
            env.GITHUB_TOKEN,
            upstream,
            true,
          ),
          selected.installer,
        );
      } catch {
        return reply(502, { error: "Update service unavailable" });
      }
    },
  };
}

export default createGateway();
