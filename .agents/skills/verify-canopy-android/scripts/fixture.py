#!/usr/bin/env python3
"""Add same-document and popup navigations to the shared Canopy page fixtures."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "verify-canopy" / "fixtures"))
from server import DualStack, Handler

ROUTES = b"""<!doctype html>
<meta name="viewport" content="width=device-width">
<title>Routes</title>
<h1>Routes</h1>
<button onclick="visit('Search')">Search</button>
<button onclick="visit('Result')">Result</button>
<p><a target="_blank" href="/p/Linked">Open link</a></p>
<button onclick="window.open('/p/Popup')">Open popup</button>
<script>
function render() {
  document.title = document.querySelector('h1').textContent = location.pathname.split('/').pop();
}
function visit(name) {
  history.pushState(null, '', '/routes/' + name);
  render();
}
addEventListener('popstate', render);
render();
</script>"""

PROFILES = b"""<!doctype html>
<meta name="viewport" content="width=device-width">
<h1></h1>
<button onclick="remember('Personal')">Set Personal</button>
<button onclick="remember('Work')">Set Work</button>
<button onclick="window.open('/p/ProfilePopup')">Open popup</button>
<script>
function remember(name) {
  document.cookie = 'name=' + name + '; path=/; max-age=86400';
  localStorage.name = name;
  render();
}
function render() {
  document.title = document.querySelector('h1').textContent =
    location.pathname + ' cookie ' + (document.cookie || 'empty') + ' local ' + (localStorage.name || 'empty');
}
render();
</script>"""


class AndroidHandler(Handler):
    def do_GET(self):
        if self.path in ("/p/Routes", "/routes/Search", "/routes/Result"):
            body = ROUTES
        elif self.path in ("/p/Profiles", "/p/ProfilePopup", "/p/SharedLink"):
            body = PROFILES
        else:
            return super().do_GET()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


if __name__ == "__main__":
    with DualStack(("::", 0), AndroidHandler) as server:
        print(server.server_address[1], flush=True)
        server.serve_forever()
