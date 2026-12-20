#!/usr/bin/env python3
"""A browser for the Matrix tests: logs in on the test setup's MAS page and agrees, so MAS
sends it back to the app's address. Usage: mas_browser.py URL USER PASSWORD"""

import html
import http.cookiejar
import re
import sys
import urllib.parse
import urllib.request

url, user, password = sys.argv[1:4]
jar = http.cookiejar.CookieJar()
web = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))


def form_fields(page):
    """The hidden fields and the submit button of the page's form."""
    fields = {}
    for tag in re.findall(r"<input[^>]*>", page):
        name = re.search(r'name="([^"]*)"', tag)
        value = re.search(r'value="([^"]*)"', tag)
        if name and 'type="hidden"' in tag:
            fields[name.group(1)] = html.unescape(value.group(1) if value else "")
    for tag in re.findall(r"<button[^>]*>", page):
        name = re.search(r'name="([^"]*)"', tag)
        value = re.search(r'value="([^"]*)"', tag)
        if name and value and name.group(1) not in fields:
            fields[name.group(1)] = html.unescape(value.group(1))
            break
    return fields


mas = urllib.parse.urlparse(url).netloc
r = web.open(url)
for _ in range(6):
    here = r.geturl()
    if urllib.parse.urlparse(here).netloc != mas and re.search(r"[?&]code=", here):
        print("back at", here.split("?")[0])
        sys.exit(0)
    page = r.read().decode()
    fields = form_fields(page)
    if 'name="username"' in page:
        fields.update(username=user, password=password)
    if "csrf" not in fields:
        sys.exit(f"no form at {here}:\n{page[:2000]}")
    r = web.open(here, urllib.parse.urlencode(fields).encode())
sys.exit(f"not back after the forms, at {r.geturl()}")
