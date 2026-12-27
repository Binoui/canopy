#!/usr/bin/env python3
"""Fixture site for verify-canopy runs. Any host, any path.

/p/<Title_with_underscores> answers a small article page titled from the path.
Listens on [::] so *.localhost (which resolves to ::1) and 127.0.0.1 both work.
Usage: server.py PORT (0 picks a free port). Prints the bound port on its first line.
"""
import base64
import html
import json
import socket
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import unquote


COLUMN_PROOF = """<style>
#column-proof { position: fixed; right: 16px; top: 12px; padding: 8px 12px; background: #fff;
                border: 1px solid #dedbd2; border-radius: 8px; font: 13px system-ui; }
#column-pulse { display: inline-block; width: 16px; height: 16px; margin-right: 8px;
                background: #2f9e5f; vertical-align: middle; animation: pulse 1.6s linear infinite; }
@keyframes pulse { to { transform: rotate(180deg); } }
</style>
<aside id="column-proof"><i id="column-pulse"></i><output id="column-state"></output>
<button id="column-fullscreen" onclick="document.body.requestFullscreen()">Fullscreen</button></aside>
<p style="min-height:2200px">Scroll this page to test where it reopens.</p>
<script>
  const state = document.getElementById('column-state');
  let clicks = 0;
  let scrollTimer;
  function report(event, details = {}) {
    const size = { width: innerWidth, height: innerHeight, scroll: Math.round(scrollY) };
    state.textContent = `${size.width} × ${size.height}, scroll ${size.scroll}, clicks ${clicks} `;
    fetch('/column-proof-event', { method: 'POST', keepalive: true,
      body: JSON.stringify({ event, ...size, ...details }) }).catch(() => {});
  }
  addEventListener('load', () => report('load'));
  addEventListener('resize', () => report('resize'));
  addEventListener('scroll', () => {
    clearTimeout(scrollTimer);
    scrollTimer = setTimeout(() => report('scroll'), 160);
  }, { passive: true });
  addEventListener('click', event => report('click', { x: event.clientX, y: event.clientY, clicks: ++clicks }));
  document.addEventListener('fullscreenchange', () => report('fullscreen', { on: !!document.fullscreenElement }));
</script>"""


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        if self.path != '/column-proof-event':
            self.send_error(404)
            return
        try:
            length = int(self.headers.get('Content-Length', '0'))
            if not 0 < length <= 1024:
                self.send_error(400)
                return
            event = json.loads(self.rfile.read(length))
        except ValueError:
            self.send_error(400)
            return
        print(json.dumps(event), file=sys.stderr, flush=True)
        self.send_response(204)
        self.end_headers()

    def do_GET(self):
        if self.path.startswith('/data/'):
            action = self.path[6:]
            if action == 'worker.js':
                self.send_response(200)
                self.send_header('Content-Type', 'text/javascript')
                self.end_headers()
                self.wfile.write(b'self.addEventListener("install", () => self.skipWaiting())')
                return
            if action == 'memo':
                self.send_response(200)
                self.send_header('Cache-Control', 'max-age=3600')
                self.end_headers()
                self.wfile.write(b'memo')
                return
            if action == 'cookies':
                self.send_response(200)
                self.send_header('Cache-Control', 'no-store')
                self.end_headers()
                self.wfile.write(self.headers.get('Cookie', '').encode())
                return
            self.send_response(200)
            self.send_header('Content-Type', 'text/html; charset=utf-8')
            self.send_header('Cache-Control', 'no-store')
            if action == 'seed':
                self.send_header('Set-Cookie', 'secret=yes; HttpOnly; Max-Age=3600; Path=/')
            self.end_headers()
            self.wfile.write(b"""<!doctype html><title>Checking</title><p>Saved article</p>
            <script type="module">
            if (location.pathname.endsWith('/seed')) {
                document.cookie = 'plain=yes; Max-Age=3600; Path=/';
                localStorage.note = 'test';
                await new Promise((resolve, reject) => {
                    const open = indexedDB.open('notes', 1);
                    open.onsuccess = () => { open.result.close(); resolve(); };
                    open.onerror = reject;
                });
                await caches.open('notes');
                await navigator.serviceWorker.register('worker.js');
                await navigator.serviceWorker.ready;
                await (await fetch('memo')).text();
            }
            const cookies = await (await fetch('cookies')).text();
            const cached = await fetch('memo', {mode:'same-origin', cache:'only-if-cached'}).catch(() => null);
            const state = [
                document.cookie.includes('plain=yes'), cookies.includes('secret=yes'), !!cached?.ok,
                !!localStorage.note, (await indexedDB.databases()).some(db => db.name === 'notes'),
                await caches.has('notes'), !!await navigator.serviceWorker.getRegistration()
            ].map(Number).join('');
            document.title = location.hostname + ' ' + state;
            document.body.append(document.title);
            </script>""")
            return
        if self.path.startswith('/slow/'):
            time.sleep(12)
        if self.path == '/favorite.png':
            data = base64.b64decode(
                'iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAI0lEQVR4nGO8rV7OQApgIkk1w6gG4gATkergYFQDMYDkUAIAtE4Bmb5SoK4AAAAASUVORK5CYII='
            )
            self.send_response(200)
            self.send_header('Content-Type', 'image/png')
            self.send_header('Content-Length', str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        if self.path.startswith('/favicon'):
            self.send_response(404)
            self.end_headers()
            return
        title = unquote(self.path.rsplit('/', 1)[-1]).replace('_', ' ') or 'Home'
        host = (self.headers.get('Host') or 'site').split(':')[0]
        links = ''.join(
            f'<li><a href="/p/{html.escape(title.replace(" ", "_"))}_{n}">A linked page number {n}</a></li>'
            for n in range(1, 9)
        )
        tools = ''
        if self.path == '/p/Harvest':
            tools = """<input value="private-draft"><textarea>private-draft</textarea>
            <div contenteditable>private-draft</div><select><option>private-draft</option></select>
            <script>setTimeout(() => document.querySelector('main').prepend('Persimmons ripen after frost.'), 1500)</script>"""
        if self.path == '/p/Account':
            tools = '<input type="password">'
        if self.path == '/p/Route':
            tools = """<script>setTimeout(() => {
                history.pushState({}, '', '/p/Next');
                setTimeout(() => document.querySelector('main').textContent = 'New article', 1500);
            }, 500)</script>"""
        if self.path == '/p/Busy':
            tools = """<script>addEventListener('load', () => setTimeout(() => {
                const end = performance.now() + 2000;
                while (performance.now() < end) {}
                document.querySelector('main').append('late answer');
            }, 0))</script>"""
        if self.path == '/p/Long':
            tools = """<script>document.querySelector('main').prepend('é'.repeat(199999) + '🍁tail')</script>"""
        if self.path == '/p/Escape_probe':
            tools = """<script>
            let escapes = 0;
            addEventListener('keydown', event => {
              if (event.key === 'Escape') document.title = 'Escape received ' + ++escapes;
            });
            </script>"""
        if self.path == '/p/Strip_proof':
            tools = (
                '''<p><button onclick="history.pushState({}, '', '#step'); this.textContent='History step added'">Add a history step</button></p>'''
                '<p><a href="/slow/Slow_Later">Slow Later</a></p>'
            )
        if self.path == '/p/Column_actions':
            tools = '<p><a href="/p/Column_sound">Column sound</a></p>'
        if self.path == '/p/Column_sound':
            tools = """<p><button onclick="
              const audio = new AudioContext(), tone = audio.createOscillator();
              const volume = audio.createGain();
              volume.gain.value = 0.015;
              tone.connect(volume).connect(audio.destination);
              tone.start();
              audio.resume();
              this.disabled = true;
              this.textContent = 'Playing';
            ">Play sound</button></p>"""
        proof = COLUMN_PROOF if self.path == '/p/Column_proof' else ''
        icon = '<link rel="icon" href="/favorite.png">' if self.path == '/p/Favorite_proof' else ''
        if self.path == "/p/Shared_icon":
            icon = f'<link rel="icon" href="http://cdn.localhost:{self.server.server_port}/favorite.png">'
        body = f"""<!doctype html><meta charset="utf-8"><title>{html.escape(title)}</title>{icon}
<style>body{{font:16px/1.6 system-ui,sans-serif;margin:0;background:#f6f4ee;color:#23221f}}
header{{padding:14px 28px;border-bottom:1px solid #dedbd2;background:#fff;font-weight:600}}
main{{max-width:720px;margin:36px auto;padding:0 24px}}h1{{font:600 34px/1.2 Georgia,serif}}</style>
<header>{html.escape(host)}</header><main><h1>{html.escape(title)}</h1>
<p>A fixture page. Its only job is to give the chrome above it something to sit on.
Use the tabs, strip and column to move between its pages.</p>{tools}<ul>{links}</ul>
<p>{'Filler paragraph for scrolling. ' * 60}</p>{proof}</main>"""
        data = body.encode()
        self.send_response(200)
        self.send_header('Content-Type', 'text/html; charset=utf-8')
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class DualStack(ThreadingHTTPServer):
    address_family = socket.AF_INET6

    def server_bind(self):
        self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 0)
        super().server_bind()


if __name__ == '__main__':
    server = DualStack(('::', int(sys.argv[1])), Handler)
    print(server.server_address[1], flush=True)
    server.serve_forever()
