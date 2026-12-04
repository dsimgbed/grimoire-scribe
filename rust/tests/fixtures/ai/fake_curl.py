#!/usr/bin/env python3
"""Stand-in for /usr/bin/curl in the Ask tests. Stdlib only.

Logs one JSON line per call to $FAKE_CURL_LOG: the argv (space-joined), the url, the method, every header
it received (the -K file's `header = ...` lines and the -H arguments), the body it was sent, and the -K
file's mode. It answers from $FAKE_CURL_REPLY_DIR with n = the call count (1 for the first call):
<n>.json is the body (written to -o), <n>.status the HTTP code (default 200, printed for -w),
<n>.headers is written to the -D file when there is one, and <n>.exit makes curl exit with that code."""
import json
import os
import re
import sys


def main():
    a = sys.argv[1:]
    method, url, cfg, out, hdr_out, body_file = "GET", "", None, None, None, None
    headers = []
    i = 0
    while i < len(a):
        x = a[i]
        if x == "-X":
            method = a[i + 1]; i += 2
        elif x == "-K":
            cfg = a[i + 1]; i += 2
        elif x == "-o":
            out = a[i + 1]; i += 2
        elif x == "-D":
            hdr_out = a[i + 1]; i += 2
        elif x == "-H":
            headers.append(a[i + 1]); i += 2
        elif x == "--data-binary":
            body_file = a[i + 1][1:] if a[i + 1].startswith("@") else None; i += 2
        elif x in ("-w", "--connect-timeout", "--max-time"):
            i += 2
        elif x.startswith("-"):
            i += 1
        else:
            url = x; i += 1
    cfg_mode = None
    if cfg and os.path.exists(cfg):
        cfg_mode = oct(os.stat(cfg).st_mode & 0o777)
        with open(cfg) as f:
            for m in re.finditer(r'^header\s*=\s*"([^"]*)"', f.read(), re.M):
                headers.append(m.group(1))
    body = None
    if body_file:
        with open(body_file) as f:
            body = f.read()
    log = os.environ.get("FAKE_CURL_LOG")
    n = 1
    if log and os.path.exists(log):
        with open(log) as f:
            n += sum(1 for _ in f)
    if log:
        with open(log, "a") as f:
            f.write(json.dumps({"argv": " ".join(sys.argv[1:]), "method": method, "url": url,
                                "headers": "\n".join(headers), "body": body, "cfg_mode": cfg_mode}) + "\n")
    d = os.environ.get("FAKE_CURL_REPLY_DIR", "")

    def read(ext):
        p = os.path.join(d, "%d.%s" % (n, ext))
        if os.path.exists(p):
            with open(p) as f:
                return f.read()
        return None

    code = read("exit")
    if code is not None and code.strip():
        sys.stderr.write("curl: (%s) fake failure\n" % code.strip())
        sys.exit(int(code.strip()))
    reply = read("json")
    if out and reply is not None:
        with open(out, "w") as f:
            f.write(reply)
    h = read("headers")
    if hdr_out and h is not None:
        with open(hdr_out, "w") as f:
            f.write(h)
    status = (read("status") or "200").strip()
    sys.stdout.write(status)
    sys.exit(0)


main()
