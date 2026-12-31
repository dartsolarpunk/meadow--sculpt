#!/usr/bin/env python3
"""Uploads an app bundle to one Google Play testing track, and nothing else.

Usage: upload.py FILE.aab TRACK STATUS NOTES
Needs PLAY_TOKEN (a short-lived access token) in the environment. The first bundle of a new app has to be
uploaded by hand in Play Console; Google's API only works after that.
"""
import json, os, sys, urllib.error, urllib.request

PACKAGE = "com.dm.meadowsculpt"
HOST = os.environ.get("PLAY_HOST", "https://androidpublisher.googleapis.com")
TRACKS = ("internal", "alpha")  # internal testing and the default closed test; never production
STATUSES = ("draft", "completed")


def call(method, path, body=None, data=None):
    url = f"{HOST}{path}"
    headers = {"Authorization": "Bearer " + os.environ["PLAY_TOKEN"]}
    if data is not None:
        headers["Content-Type"] = "application/octet-stream"
    elif body is not None:
        data, headers["Content-Type"] = json.dumps(body).encode(), "application/json"
    elif method == "POST":
        data = b""
    try:
        with urllib.request.urlopen(urllib.request.Request(url, data, headers, method=method), timeout=300) as r:
            text = r.read()
            return json.loads(text) if text else {}
    except urllib.error.HTTPError as e:
        sys.exit(f"Google Play said no ({e.code}) to {method} {path}:\n{e.read().decode(errors='replace')}")


def main():
    if len(sys.argv) != 5:
        sys.exit(__doc__)
    path, track, status, notes = sys.argv[1:]
    if track not in TRACKS or status not in STATUSES:
        sys.exit(f"Track must be one of {TRACKS} and status one of {STATUSES}.")
    if len(notes) > 500:
        sys.exit("Release notes can be 500 characters at most.")
    base = f"/androidpublisher/v3/applications/{PACKAGE}/edits"
    edit = call("POST", base, {})["id"]
    with open(path, "rb") as f:
        code = call("POST", f"/upload{base}/{edit}/bundles?uploadType=media", data=f.read())["versionCode"]
    release = {"versionCodes": [str(code)], "status": status}
    if notes.strip():
        release["releaseNotes"] = [{"language": "en-US", "text": notes.strip()}]
    call("PUT", f"{base}/{edit}/tracks/{track}", {"track": track, "releases": [release]})
    call("POST", f"{base}/{edit}:commit")
    print(f"Build {code} is on the {track} track as {status}.")


if __name__ == "__main__":
    main()
