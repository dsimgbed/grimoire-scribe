#!/usr/bin/env python3
"""Stand-in for /usr/bin/curl in Drive sync scenarios. Stdlib only.

Answers Google OAuth token requests with HTTP 401 invalid_grant so the scenario
exercises the real background child -> CurlHttp -> sync_run -> NeedsSignIn -> last.ini
error path without touching the network.
"""
import json
import sys


def main():
    a = sys.argv[1:]
    out = None
    hdr = None
    i = 0
    while i < len(a):
        x = a[i]
        if x == "-o" and i + 1 < len(a):
            out = a[i + 1]
            i += 2
        elif x == "-D" and i + 1 < len(a):
            hdr = a[i + 1]
            i += 2
        elif x in ("-X", "-K", "-H", "-w", "--connect-timeout", "--max-time", "--data-binary", "--max-filesize"):
            i += 2
        else:
            i += 1
    if hdr:
        with open(hdr, "w") as f:
            f.write("HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\n\r\n")
    if out:
        with open(out, "w") as f:
            json.dump({"error": "invalid_grant", "error_description": "Token has been expired or revoked."}, f)
    sys.stdout.write("401")
    sys.exit(0)


if __name__ == "__main__":
    main()
