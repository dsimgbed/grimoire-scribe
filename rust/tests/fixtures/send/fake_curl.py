#!/usr/bin/env python3
"""Stand-in for /usr/bin/curl in the Send-to-GitHub tests. Stdlib only.

Logs one JSON line per call to $FAKE_CURL_LOG (never the token: only cfg_has_auth) and answers the
GitHub Git Data API with canned JSON. The behaviour is chosen by the repo in the URL (see MODES)."""
import json
import os
import re
import sys


def main():
    a = sys.argv[1:]
    method, url, cfg, out, body_file = "GET", "", None, None, None
    i = 0
    while i < len(a):
        x = a[i]
        if x in ("-X",):
            method = a[i + 1]; i += 2
        elif x == "-K":
            cfg = a[i + 1]; i += 2
        elif x == "-o":
            out = a[i + 1]; i += 2
        elif x == "--data-binary":
            body_file = a[i + 1][1:] if a[i + 1].startswith("@") else None; i += 2
        elif x in ("-H", "-w", "--connect-timeout", "--max-time"):
            i += 2
        elif x.startswith("-"):
            i += 1
        else:
            url = x; i += 1
    cfg_text = ""
    if cfg and os.path.exists(cfg):
        with open(cfg) as f:
            cfg_text = f.read()
    m = re.search(r'header\s*=\s*"Authorization:\s*([^"]*)"', cfg_text)
    auth_value = m.group(1) if m else None
    cfg_mode = oct(os.stat(cfg).st_mode & 0o777) if cfg and os.path.exists(cfg) else None
    body = None
    if body_file:
        with open(body_file) as f:
            body = f.read()
    repo_m = re.search(r"/repos/([^/]+/[^/]+)/", url)
    repo = repo_m.group(1) if repo_m else ""
    path = url.split("api.github.com", 1)[-1]
    log = os.environ.get("FAKE_CURL_LOG")
    prior_patches = 0
    if log and os.path.exists(log):
        with open(log) as f:
            prior_patches = sum(1 for l in f if '"method": "PATCH"' in l)
    if log:
        with open(log, "a") as f:
            f.write(json.dumps({"argv": sys.argv[1:], "method": method, "url": url, "body": body,
                                "cfg_has_auth": auth_value is not None, "cfg_mode": cfg_mode}) + "\n")

    def reply(code, obj):
        if out:
            with open(out, "w") as f:
                json.dump(obj, f)
        sys.stdout.write(str(code))
        sys.exit(0)

    if "offline" in repo:
        sys.stderr.write("curl: (7) Failed to connect\n")
        sys.exit(7)
    if "denied" in repo:
        reply(401, {"message": "Bad credentials"})
    if "forbidden" in repo:
        reply(403, {"message": "Forbidden"})
    if "missing" in repo:
        reply(404, {"message": "Not Found"})
    if "leakylong" in repo:
        tok = (auth_value or "").split()[-1] if auth_value else ""
        reply(500, {"message": "\u20ac" * 131 + tok + " tail"})
    if "leaky" in repo:
        reply(500, {"message": "boom: " + (auth_value or "")})
    if method == "PATCH":
        if "alwaysracy" in repo or ("racy" in repo and prior_patches == 0):
            reply(422, {"message": "Update is not a fast forward"})
        reply(200, {"object": {"sha": "c1"}})
    if method == "GET" and "/git/ref/heads/" in path:
        reply(200, {"object": {"sha": "c0"}})
    if method == "GET" and "/git/commits/" in path:
        reply(200, {"tree": {"sha": "t0"}})
    if method == "POST" and path.endswith("/git/blobs"):
        reply(201, {"sha": "b1"})
    if method == "POST" and path.endswith("/git/trees"):
        reply(201, {"sha": "t1"})
    if method == "POST" and path.endswith("/git/commits"):
        reply(201, {"sha": "c1"})
    reply(500, {"message": "fake_curl: unexpected " + method + " " + path})


main()
