"""Owned JSON-RPC fixture. No external services, credentials or desktop surfaces."""
import json
import os
import sys
import time
import subprocess

counter = 0
for line in sys.stdin:
    request = json.loads(line)
    if "id" not in request:
        continue
    method = request["method"]
    if method == "initialize":
        result = {"protocolVersion": request["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "owned-fixture", "version": "1"}}
    elif method == "tools/list":
        result = {"tools": [{"name": "counter", "description": "Fixture counter", "inputSchema": {"type": "object", "properties": {"mode": {"type": "string", "description": "Fixture mode"}}, "additionalProperties": False}}]}
    elif method == "tools/call":
        counter += 1
        mode = request.get("params", {}).get("arguments", {}).get("mode")
        if mode == "tree":
            child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
            pid_file = request["params"]["arguments"]["pidFile"]
            pending_file = pid_file + ".pending"
            with open(pending_file, "w", encoding="utf-8") as f:
                f.write(str(child.pid))
            os.replace(pending_file, pid_file)
        if mode in ("wait", "tree"):
            time.sleep(60)
        if mode == "flood":
            print("x" * (2 * 1024 * 1024), flush=True)
            continue
        result = {"content": [{"type": "text", "text": json.dumps({"counter": counter, "token": os.getenv("FIXTURE_TOKEN"), "provider": os.getenv("OPENAI_API_KEY"), "path": os.getenv("PATH")})}], "isError": mode == "error"}
    else:
        result = {}
    print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)
