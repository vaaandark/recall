#!/usr/bin/env python3
"""
Minimal external SessionProvider plugin example (~70 lines) for Recall.
Drop this directory into `~/.recall/providers/claude-code/` to automatically index
Claude Code JSONL sessions without recompiling Recall!
"""
import glob, json, os, sys, time

ROOT = os.path.expanduser("~/.claude/projects")


def handle_detect(_params):
    avail = os.path.isdir(ROOT)
    return {
        "available": avail,
        "roots": [ROOT] if avail else [],
        "detail": f"Claude Code projects dir: {ROOT}" if avail else "Not found",
    }


def handle_list_changes(params):
    cursor = params.get("cursor") or {}
    min_ms = int(cursor.get("value") or 0)
    upserted = []
    max_ms = min_ms
    for path in glob.glob(os.path.join(ROOT, "*", "*.jsonl")):
        mtime_ms = int(os.path.getmtime(path) * 1000)
        if mtime_ms <= min_ms:
            continue
        max_ms = max(max_ms, mtime_ms)
        sid = os.path.splitext(os.path.basename(path))[0]
        proj = os.path.basename(os.path.dirname(path))
        upserted.append({
            "uid": f"claude-code:{sid}",
            "provider_id": "claude-code",
            "native_id": sid,
            "client_surface": "cli",
            "title": f"Claude Code {sid[:8]}",
            "preview": "",
            "workspace_path": proj.replace("-", "/"),
            "is_archived": False,
            "created_at_ms": mtime_ms,
            "updated_at_ms": mtime_ms,
            "locator": {"kind": "file", "primary_path": path},
            "watermark": f"m:{mtime_ms}",
            "capabilities": ["resume"],
        })
    return {
        "upserted": upserted,
        "deleted_uids": [],
        "next_cursor": {"value": str(max_ms), "updated_at_ms": int(time.time() * 1000)},
    }


def handle_fetch_turns(params):
    path = params["locator"]["primary_path"]
    from_turn = int(params.get("from_turn") or 0)
    turns, idx = [], 0
    with open(path, "r", encoding="utf-8", errors="ignore") as f:
        for line in f:
            try:
                obj = json.loads(line)
            except Exception:
                continue
            role = obj.get("type")
            if role not in ("user", "assistant"):
                continue
            msg = obj.get("message", {})
            content = msg.get("content", "")
            if isinstance(content, list):
                content = "\n".join(c.get("text", "") for c in content if isinstance(c, dict))
            if not content.strip():
                continue
            idx += 1
            if idx >= from_turn:
                turns.append({
                    "turn_index": idx,
                    "role": role,
                    "timestamp_ms": 0,
                    "text": content.strip(),
                })
    return turns


def handle_build_resume_action(params):
    sess = params["session"]
    return {
        "kind": "shell_command",
        "program": "claude",
        "args": ["--resume", sess["native_id"]],
        "cwd": sess.get("workspace_path") or None,
        "display": f"claude --resume {sess['native_id']}",
    }


HANDLERS = {
    "detect": handle_detect,
    "list_changes": handle_list_changes,
    "fetch_turns": handle_fetch_turns,
    "watch_targets": lambda _p: [{"path": ROOT, "recursive": True, "debounce_ms": 1500}] if os.path.isdir(ROOT) else [],
    "build_resume_action": handle_build_resume_action,
}


def main():
    line = sys.stdin.readline()
    if not line:
        return
    req = json.loads(line)
    req_id = req.get("id", 1)
    method = req.get("method", "")
    try:
        if method not in HANDLERS:
            raise ValueError(f"Unsupported method: {method}")
        res = HANDLERS[method](req.get("params") or {})
        out = {"jsonrpc": "2.0", "id": req_id, "result": res}
    except Exception as e:
        out = {"jsonrpc": "2.0", "id": req_id, "error": {"code": -32000, "message": str(e)}}
    sys.stdout.write(json.dumps(out, ensure_ascii=False) + "\n")
    sys.stdout.flush()


if __name__ == "__main__":
    main()
