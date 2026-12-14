from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread
from time import sleep
from urllib.parse import parse_qs
from pathlib import Path
import sys


class Login(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def page(self, title, body, signed_in=False):
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        if signed_in:
            self.send_header("Set-Cookie", "remember=yes; Max-Age=3600; HttpOnly; SameSite=Lax; Path=/")
            self.send_header("Set-Cookie", "visit=yes; HttpOnly; SameSite=Lax; Path=/")
        self.end_headers()
        self.wfile.write(f"""<!doctype html><title>{title}</title>
<style>body{{background:white;margin:60px;font:24px sans-serif}}input,button{{display:block;font:22px sans-serif;padding:8px;margin:12px}}</style>
<h2>{title}</h2>{body}""".encode())

    def do_GET(self):
        if self.path == "/list.txt":
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.end_headers()
            self.wfile.write(b"[Adblock Plus 2.0]\n/canopy-tracker.js$script\n")
            return
        if self.path == "/theme":
            self.page("Checking", """<script>
const theme = matchMedia('(prefers-color-scheme: dark)');
function report() { document.title = theme.matches ? 'Dark' : 'Light'; }
theme.onchange = report;
report();
</script>""")
            return
        if self.path == "/privacy":
            self.page("Checking", """
<script src="/canopy-tracker.js"></script><script src="/control.js"></script>
<button style="width:220px;height:80px" onclick="probe()">Try again</button>
<script>
document.title = window.control ? (window.tracker ? 'Allowed' : 'Blocked') : 'Broken';
function probe() {
  const script = document.createElement('script');
  script.src = '/canopy-tracker.js';
  script.onload = () => document.title = 'Allowed live';
  script.onerror = () => document.title = 'Blocked live';
  document.head.append(script);
}
</script>""")
            return
        if self.path in ("/canopy-tracker.js", "/control.js"):
            name = "tracker" if "tracker" in self.path else "control"
            with Path(sys.argv[1]).with_suffix(".requests").open("a") as log:
                print(name, file=log)
            self.send_response(200)
            self.send_header("Content-Type", "application/javascript")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(f"window.{name}=true".encode())
            return
        if self.path == "/slow":
            Path(sys.argv[1]).with_suffix(".loading").touch()
            sleep(4)
            try:
                self.page("Uncancelled", "")
            except ConnectionError:
                pass
            return
        if self.path == "/state":
            cookie = self.headers.get("Cookie", "")
            title = "Remembered" if "remember=yes" in cookie else "Anonymous"
            if "visit=yes" in cookie:
                title += " session"
            self.page(title, "<script>if(localStorage.user) document.title+=' local'</script>")
        elif self.path == "/frame":
            self.page("Embedded", '<iframe src="/login"></iframe><script>onmessage=()=>document.title="Unexpected"</script>')
        elif self.path == "/favicon.ico":
            self.send_error(404)
        else:
            self.page("Login", """
<form action="/submit" method=post>
  <input name=user autocomplete=username autofocus>
  <input name=pass type=password autocomplete=current-password>
  <button>Sign in</button>
</form>
<script>
const form = document.forms[0];
if (location.pathname == '/hidden') form.hidden = true;
if (location.pathname == '/username') form.pass.remove();
if (location.pathname == '/inline') {
  form.onsubmit = event => {
    event.preventDefault();
    form.remove();
    document.title = 'Signed in';
  };
}
if (location.pathname == '/untrusted') {
  setTimeout(() => {
    form.user.value = 'injected';
    form.pass.value = 'discard';
    form.dispatchEvent(new Event('submit'));
    form.remove();
    document.title = 'Simulated';
  }, 600);
}
onhashchange = () => document.title = 'Jumped';
if (location.pathname == '/new') form.pass.autocomplete = 'new-password';
if (location.pathname == '/later') {
  form.remove();
  setTimeout(() => document.body.append(form), 500);
}
window.canopyLoginBridge = {postMessage: () => document.title = 'Unexpected'};
window.__canopyLogins = {fill: () => document.title = 'Unexpected'};
form.oninput = () => {
  if (parent !== window) parent.postMessage('input', '*');
  if (location.pathname == '/username') {
    document.title = form.user.value === 'tester' ? 'Username' : 'Unexpected';
    return;
  }
  if (['/new', '/hidden', '/other'].includes(location.pathname)) {
    document.title = 'Unexpected';
    return;
  }
  if (form.user.value == 'tester' && form.pass.value == 'sample-test-login') document.title = 'Filled';
  if (form.user.value == 'guest' && form.pass.value == 'other-test-login') document.title = 'Guest';
  if (form.user.value == 'tester' && form.pass.value == 'updated-test-login') document.title = 'Updated';
};
</script>""")

    def do_POST(self):
        fields = parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode())
        accepted = [
            {"user": ["tester"], "pass": ["sample-test-login"]},
            {"user": ["tester"], "pass": ["updated-test-login"]},
        ]
        if self.path != "/submit" or fields not in accepted:
            self.page("Rejected", "<input type=password>")
            return
        self.page("Welcome", "<script>localStorage.user='yes'</script>", signed_in=True)


site, other = (ThreadingHTTPServer(("127.0.0.1", 0), Login) for _ in range(2))
Thread(target=other.serve_forever, daemon=True).start()
Path(sys.argv[1]).write_text(f"{site.server_port} {other.server_port}\n")
site.serve_forever()
