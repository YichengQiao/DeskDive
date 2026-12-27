"""Send synthetic labels to the annotation_mcp example over real stdio."""
import json
from pathlib import Path
import queue
import subprocess
import sys
import threading
import time


def check(exe, report=print):
    with subprocess.Popen(
        [str(exe)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        encoding="utf-8", bufsize=1,
    ) as child:
        inbox = queue.Queue()

        def read():
            for line in child.stdout:
                inbox.put(json.loads(line))
            inbox.put(None)

        def rpc(n, method, **params):
            msg = {"jsonrpc": "2.0", "method": method, "params": params}
            if n is not None:
                msg["id"] = n
            print(json.dumps(msg), file=child.stdin, flush=True)
            if n is None:
                return
            deadline = time.monotonic() + 15
            while True:
                reply = inbox.get(timeout=max(0, deadline - time.monotonic()))
                if reply is None:
                    raise RuntimeError("Server exited before replying")
                if reply.get("id") == n:
                    break
            result = reply.get("result", {})
            if "result" not in reply or result.get("isError"):
                raise RuntimeError(f"RPC {n} failed: {reply.get('error', {}).get('code')}")
            report({"id": n, "method": params.get("name", method),
                    "status": result.get("structuredContent", {}).get("status", "ok")})

        try:
            report({"pid": child.pid})
            threading.Thread(target=read, daemon=True).start()
            rpc(1, "initialize", protocolVersion="2025-06-18", capabilities={},
                clientInfo={"name": "annotation-viewer", "version": "1"})
            rpc(None, "notifications/initialized")
            rpc(2, "tools/call", name="session_status", arguments={})
            time.sleep(1.2)
            frames = [
                ["Overlay hint: test annotation"],
                [],
                ["Лазурная птица", "Медный клён"],
                [],
                ["Янтарный маяк"],
                [],
            ]
            for n, labels in enumerate(frames, 3):
                shapes = [
                    {"label": {"at": {"x": 0.5, "y": 0.12 + 0.16 * i}, "text": text}}
                    for i, text in enumerate(labels)
                ]
                rpc(n, "tools/call", name="overlay_annotate", arguments={"shapes": shapes})
                time.sleep(1.6)
        finally:
            child.stdin.close()
            try:
                child.wait(timeout=8)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
            report({"exit": child.returncode})
        if child.returncode:
            raise RuntimeError("Example did not exit cleanly")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(strict=True))
