#!/usr/bin/env python3
"""Stand-in for /usr/bin/curl in the GitHub fetch tests (github_fetch.rs). Stdlib only.

Logs one JSON line per call to $FAKE_CURL_LOG (never the token: only cfg_has_auth) and answers the
GitHub Git Data API: the tree is the file $FAKE_GH_TREE, each blob the file $FAKE_GH_BLOBS/<sha>.
The repo in the URL picks a failure (offline, denied, forbidden, missing, racy, alwaysracy)."""
import json
import os
import re
import sys


def main():
    a = sys.argv[1:]
    method, url, cfg, out, body_file, headers = "GET", "", None, None, None, []
    i = 0
    while i < len(a):
        x = a[i]
        if x == "-X":
            method = a[i + 1]; i += 2
        elif x == "-K":
            cfg = a[i + 1]; i += 2
        elif x == "-o":
            out = a[i + 1]; i += 2
        elif x == "-H":
            headers.append(a[i + 1]); i += 2
        elif x == "--data-binary":
            body_file = a[i + 1][1:] if a[i + 1].startswith("@") else None; i += 2
        elif x in ("-w", "--connect-timeout", "--max-time", "-D", "--max-filesize"):
            i += 2
        elif x.startswith("-"):
            i += 1
        else:
            url = x; i += 1
    cfg_text = ""
    if cfg and os.path.exists(cfg):
        with open(cfg) as f:
            cfg_text = f.read()
    has_auth = re.search(r'header\s*=\s*"Authorization:\s*Bearer [^"]+"', cfg_text) is not None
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
            f.write(json.dumps({"argv": a, "method": method, "url": url, "body": body,
                                "headers": headers, "cfg_has_auth": has_auth}) + "\n")

    def reply_bytes(code, data):
        if out:
            with open(out, "wb") as f:
                f.write(data)
        sys.stdout.write(str(code))
        sys.exit(0)

    def reply(code, obj):
        reply_bytes(code, json.dumps(obj).encode())

    if "offline" in repo:
        sys.stderr.write("curl: (7) Failed to connect\n")
        sys.exit(7)
    if not has_auth or "denied" in repo:
        reply(401, {"message": "Bad credentials"})
    if "forbidden" in repo:
        reply(403, {"message": "Resource not accessible by personal access token"})
    if "missing" in repo:
        reply(404, {"message": "Not Found"})
    if method == "GET" and "/git/ref/heads/" in path:
        reply(200, {"object": {"sha": "c0"}})
    if method == "GET" and "/git/commits/" in path:
        reply(200, {"tree": {"sha": "t0"}})
    if method == "GET" and "/git/trees/" in path and "recursive=1" in path:
        # the fetch folder's subtree (paths relative to it); after a PATCH, $FAKE_GH_TREE2 when set
        tree = os.environ["FAKE_GH_TREE"]
        if prior_patches > 0 and os.environ.get("FAKE_GH_TREE2"):
            tree = os.environ["FAKE_GH_TREE2"]
        with open(tree, "rb") as f:
            reply_bytes(200, f.read())
    if method == "GET" and path.endswith("/git/trees/t0"):
        items = [{"path": "README.md", "mode": "100644", "type": "blob", "sha": "r1", "size": 3}]
        if not os.environ.get("FAKE_GH_NOFOLDER"):
            items.append({"path": "to-kindle", "mode": "040000", "type": "tree", "sha": "d1"})
        reply(200, {"sha": "t0", "tree": items, "truncated": False})
    if method == "GET" and "/git/blobs/" in path:
        sha = path.rsplit("/", 1)[-1]
        p = os.path.join(os.environ.get("FAKE_GH_BLOBS", "/nonexistent"), sha)
        if not os.path.exists(p):
            reply(404, {"message": "Not Found"})
        with open(p, "rb") as f:
            reply_bytes(200, f.read())
    if method == "POST" and path.endswith("/git/trees"):
        reply(201, {"sha": "t1"})
    if method == "POST" and path.endswith("/git/commits"):
        reply(201, {"sha": "c1"})
    if method == "PATCH":
        if "alwaysracy" in repo or ("racy" in repo and prior_patches == 0):
            reply(422, {"message": "Update is not a fast forward"})
        reply(200, {"object": {"sha": "c1"}})
    reply(500, {"message": "fake_curl: unexpected " + method + " " + path})


main()
