from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread
from time import sleep
from urllib.parse import parse_qs
from pathlib import Path
import sys
import json
import runpy


class Login(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def page(self, title, body, signed_in=False):
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        if self.path.partition("?")[0] == "/passkey/policy":
            self.send_header("Permissions-Policy", "publickey-credentials-get=()")
        if signed_in:
            self.send_header("Set-Cookie", "remember=yes; Max-Age=3600; HttpOnly; SameSite=Lax; Path=/")
            self.send_header("Set-Cookie", "visit=yes; HttpOnly; SameSite=Lax; Path=/")
        self.end_headers()
        self.wfile.write(f"""<!doctype html><title>{title}</title>
<style>body{{background:white;margin:60px;font:24px sans-serif}}input,button{{display:block;font:22px sans-serif;padding:8px;margin:12px}}</style>
<h2>{title}</h2>{body}""".encode())

    def trail(self, title):
        with Path(sys.argv[1]).with_suffix(".trail").open("a") as log:
            print(self.command, self.path, file=log)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        if self.path in ("/trail/slow", "/trail/uncached", "/trail/change"):
            self.send_header("Cache-Control", "no-store")
            self.send_header("Set-Cookie", f"trail={title}; Path=/; SameSite=Lax")
        self.end_headers()
        self.wfile.write(f"<!doctype html><title>{title}</title>".encode())
        self.wfile.write(b"""
<style>body{height:4000px}nav{position:fixed;top:50px;left:40px;display:grid;grid-template-columns:repeat(4,180px);gap:10px}
nav>*{height:50px;background:#eee;border:0;text-align:center;font:20px/50px sans-serif}</style>
<form method=post action="/trail" id="send"></form>
<nav>
<input name="note" id="draft" form="send" autocomplete="off">
<a href="/trail/next">Next</a>
<a href="/trail/last">Last</a>
<button form="send">Send</button>
<button onclick="history.back()">Back</button>
<button onclick="history.forward()">Forward</button>
<button onclick="history.go(-2)">Two back</button>
<button onclick="route()">Route</button>
<a href="/trail/change">Leave</a>
<button onclick="label()">Check</button>
<button form="send" formaction="/trail/redirect">Redirect</button>
<button form="send" formaction="/trail/uncached">Uncached</button>
<button onclick="repeatAddress()">Same address</button>
</nav>
<script>
const nameAtLoad = document.title;
function label() {
    if (history.state?.same) document.title = history.state.same;
    else if (history.state?.route) document.title = 'Route';
    else if (history.state?.marked) document.title = [nameAtLoad, 'returned', draft.value || 'empty', scrollY].join(' ');
}
function repeatAddress() {
    history.pushState({same:'First entry'}, '', location.href);
    history.pushState({same:'Second entry'}, '', location.href);
    history.replaceState({same:'Edited entry'}, '', location.href);
    label();
}
function route() {
    history.pushState({route:true}, '', '/trail/route');
    label();
}
document.addEventListener('click', event => {
    if (nameAtLoad !== 'Result' && event.target !== draft && !history.state)
        history.replaceState({marked:true}, '', location.href);
}, true);
onpopstate = onpageshow = () => setTimeout(label, 60);
</script>""")

    def recovery(self):
        with Path(sys.argv[1]).with_suffix(".requests").open("a") as log:
            print(self.command, file=log)
        self.page(self.command, """
<form method=post><button style="position:fixed;top:80px;left:60px">Submit</button></form>
<button style="position:fixed;top:80px;left:260px"
        onclick="Notification.requestPermission().then(answer => document.title = answer)">Permission</button>
<script>
const worker = new Worker(URL.createObjectURL(new Blob(["onmessage = () => {}"])));
document.onclick = () => document.title = 'Clicked';
</script>""")

    def waiting(self):
        """A page of links to open in the background, and the pages behind them."""
        name = self.path.split("?")[0].removeprefix("/waiting").strip("/")
        base = Path(sys.argv[1])
        with base.with_suffix(".waiting").open("a") as log:
            print(name, file=log)
        if name.startswith("held"):
            while not base.with_suffix("." + name).exists():
                sleep(.05)
            return self.page(name.title(), "")
        if name == "hop":
            return self.page("Hop", "<script>setTimeout(() => location.replace('/waiting/landed'), 200)</script>")
        if name == "landed":
            return self.page("Landed", "<style>body { background:#2f9a5f }</style>")
        if name == "article":
            return self.page("Article", """
<style>body { background:#2f5fc4; color:white }</style>
<script>
alert('An unopened page cannot interrupt');
document.onvisibilitychange = () => document.title = 'Article ' + document.visibilityState;
</script>""")
        self.page("Links", """
<style>
h2 { display:none } body { margin:0 }
a { position:absolute; left:20px; width:300px; height:40px; font-size:20px } h3 { margin:0; font-size:20px }
</style>
<a style="top:20px" href="/waiting/article"><cite>example.test</cite><h3>A result heading</h3></a>
<a style="top:80px" href="/waiting/held-one">First held link</a>
<a style="top:140px" href="/waiting/hop">Moved</a>
<a style="top:200px" href="/file">Report</a>
<a style="top:260px" href="/waiting/held-two">Second held link</a>
<a style="top:60px; left:700px" href="/waiting/landed?corner">Corner</a>""")

    def form_tab(self):
        path = self.path.partition("?")[0]
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        target = path.rsplit("/", 1)[-1]
        expected = b"" if target in ("link", "receipt", "report", "next") else b"note=A%2BB+%26+C&send=" + target.encode()
        with Path(sys.argv[1]).with_suffix(".tabs").open("a") as log:
            print(self.command, path, f"equal={body == expected}", file=log)
        if target in ("redirect", "forward"):
            self.send_response(303)
            self.send_header("Location", "/form-tabs/receipt" if target == "redirect" else "/form-tabs/report")
            self.end_headers()
            return
        if path == "/form-tabs/source":
            return self.page("Source", """
<style>h2{display:none}body{margin:0}a,button{display:block;width:240px;height:60px;margin:0}</style>
<a href="/form-tabs/link" target="_blank">Link</a>
<a href="/form-tabs/next" target="report" style="position:fixed;left:300px;top:0">Next report</a>
<form method=post action="/form-tabs/blank" target="_blank">
  <input type=hidden name=note value="A+B &amp; C">
  <button name=send value=blank>Blank</button>
  <button name=send value=named formaction="/form-tabs/named" formtarget="report">Named</button>
  <button name=send value=redirect formaction="/form-tabs/redirect">Redirect</button>
  <button name=send value=reuse formaction="/form-tabs/reuse" formtarget="report">Reuse</button>
  <button name=send value=held formaction="/form-tabs/held">Held</button>
  <button name=send value=cancel formaction="/form-tabs/cancel">Cancel</button>
  <button name=send value=abort formaction="/form-tabs/abort">Abort</button>
  <button name=send value=claim formaction="/form-tabs/claim">Claim</button>
  <button name=send value=pending formaction="/form-tabs/pending" formtarget="report">Pending</button>
  <button name=send value=replace formaction="/form-tabs/replace" formtarget="report">Replace</button>
  <button name=send value=forward formaction="/form-tabs/forward" formtarget="report"
          style="position:fixed;left:300px;top:240px">Reuse with redirect</button>
</form>""")
        if target == "abort":
            self.send_response(204)
            self.end_headers()
            return
        if target in ("held", "cancel", "claim", "pending", "hidden"):
            for _ in range(300):
                if Path(sys.argv[1]).with_suffix("." + target).exists():
                    break
                sleep(.05)
            if target == "hidden":
                return self.page("Result", "<script>fetch('/seen-' + document.visibilityState)</script>")
            if target != "held":
                return
        self.page(target, """
<input style="position:fixed;top:50px;left:40px"
       oninput="document.title = location.pathname.split('/').pop() + ' ' + this.value + ' ' + !!window.opener">""")

    def do_GET(self):
        if self.path == "/seen-hidden":
            Path(sys.argv[1]).with_suffix(".seen").touch()
            self.send_response(204)
            self.end_headers()
            return
        if self.path in ("/form-tabs", "/hidden-form"):
            target = "source" if self.path == "/form-tabs" else "hidden"
            return self.page("Start", f"""
<form method=post action="/form-tabs/{target}">
  <input type=hidden name=note value="A+B &amp; C">
  <button name=send value={target} style="position:fixed;inset:0">Submit here</button>
</form>""")
        if self.path.startswith("/form-tabs/"):
            return self.form_tab()
        if self.path in ("/reload", "/reload.js"):
            version = int(Path(sys.argv[1]).with_suffix(".version").read_text())
            if self.path == "/reload":
                return self.page(f"Page {version}", """
<style>body{height:4000px}</style>
<script src="/reload.js"></script>
<script>onclick = () => document.title = 'Scroll ' + scrollY + ' history ' + history.length</script>""")
            self.send_response(200)
            self.send_header("Content-Type", "text/javascript")
            self.send_header("Cache-Control", "max-age=3600")
            self.end_headers()
            self.wfile.write(f"""document.title += ' script {version}';
document.querySelector('h2').textContent = document.title;""".encode())
            return
        if self.path.startswith("/waiting"):
            return self.waiting()
        if self.path == "/fullscreen":
            return self.page("Player", """
<style>
body {background:#2563eb}
#player:fullscreen {background:#1bff87}
button {position:fixed;left:60px;top:60px;width:180px;height:60px}
</style>
<div id=player><button>Toggle</button></div>
<script>
const player = document.querySelector('#player');
player.onclick = () => document.fullscreenElement ? document.exitFullscreen() : player.requestFullscreen();
document.onfullscreenchange = () => {
    document.title = document.fullscreenElement === player ? 'Fullscreen'
        : document.fullscreenElement === null ? 'Exited' : 'Unexpected element';
};
document.onkeydown = event => {
    if (event.ctrlKey && event.key === 'l' && document.fullscreenElement === player)
        document.title = 'Player received Ctrl+L';
};
</script>""")
        elif self.path in ("/fullscreen/float", "/fullscreen/right"):
            color = "#ffa500" if self.path.endswith("float") else "#cf40cf"
            return self.page(self.path.split("/")[-1], f"<style>body{{background:{color}}}</style>")
        if self.path == "/copy-link":
            return self.page("Copy link", """
<style>h2{display:none}body{margin:0}button{display:block;margin:0;width:240px;height:60px}</style>
<button onclick="copyLink()">Copy link</button>
<button onclick="setTimeout(copyLink, 0)">Delayed copy</button>
<button onclick="secret.select(); document.execCommand('copy'); document.title='Password'">Copy password</button>
<button onclick="link.select(); dispatchEvent(new ClipboardEvent('copy')); document.title='Synthetic'">Synthetic</button>
<button onclick="copyLink(true)">Cancel</button>
<textarea id=link style="position:absolute;left:-10000px"></textarea>
<input type=password id=secret value=fixture-only>
<script>
function copyLink(cancel = false) {
    let canceled = false;
    if (cancel) link.addEventListener('copy', event => {
        event.preventDefault();
        canceled = event.defaultPrevented;
    }, {once:true});
    link.value = location.href + '#item=13346';
    link.focus();
    link.select();
    const copied = document.execCommand('copy');
    link.blur();
    document.title = canceled ? 'Canceled' : copied ? 'Copied' : 'Failed';
}
</script>""")
        if self.path == "/write-text":
            return self.page("Write text", """
<style>h2{display:none}body{margin:0}button{display:block;margin:0;width:240px;height:60px}</style>
<button onclick="copy('direct')">Direct</button>
<button onclick="setTimeout(copy, 1500, 'delayed')">After a request</button>
<button onclick="copyItem()">Rich text</button>
<button onclick="setTimeout(copy, 6500, 'late')">Late</button>
<button onclick="copy('long', 'x'.repeat(200000))">Too long</button>
<script>
const report = (name, done) => done.then(() => name, error => name + ' ' + error.name)
    .then(title => { document.title = title; });
function copy(name, text = 'written ' + name) {
    report(name, navigator.clipboard.writeText(text));
}
function copyItem() {
    const blob = type => new Blob([type === 'text/html' ? '<b>written item</b>' : 'written item'], {type});
    report('item', navigator.clipboard.write([new ClipboardItem({
        'text/plain': blob('text/plain'), 'text/html': Promise.resolve(blob('text/html'))})]));
}
</script>""")
        if self.path == "/key-codes":
            return self.page("Key codes", """
<script>
const held = new Set();
function report(event) {
    event.preventDefault();
    if (event.type === 'keydown') held.add(event.code);
    else held.delete(event.code);
    document.title = [event.type, event.key === ' ' ? 'space' : event.key, event.code, ...held].join(' ');
}
onkeydown = onkeyup = report;
</script>""")
        if self.path in ("/keys", "/keys/popup"):
            self.page("Keyboard", """
<style>h2{display:none}body{margin:0}input,button{width:240px;height:50px;box-sizing:border-box}</style>
<input id=note autofocus><input type=password id=secret value=fixture-only>
<button onclick="window.open('/keys/popup', 'keys', 'width=480,height=350')">Popup</button>
<script>
let held = false, repeats = false, starts = 0, ends = 0;
const modifiers = [];
function report() {
    const field = document.activeElement;
    const value = field === secret ? 'password' + secret.value.length : note.value;
    const page = window.opener ? window.opener.document : document;
    page.title = [window.opener ? 'popup' : 'page', value || '_', field.selectionStart,
                  field.selectionEnd, held ? 'held' : 'up', +repeats, starts, ends].join(' ');
}
onkeydown = event => {
    if (event.key === 'Shift' || event.key === 'ArrowLeft' && event.shiftKey) modifiers.push(event.key);
    if (event.key === 'd') {
        held = true;
        repeats ||= event.repeat;
    }
    if (event.key === 'F8') {
        note.select();
        document.execCommand('copy');
        dispatchEvent(new KeyboardEvent('keydown', {key: 'c', ctrlKey: true}));
        dispatchEvent(new ClipboardEvent('copy'));
    }
    report();
};
onkeyup = event => {
    if (event.key === 'Shift') modifiers.push('released');
    if (event.key === 'F7') {
        document.title = modifiers.slice(-3).join(' ');
        return;
    }
    if (event.key === 'd') held = false;
    report();
};
oninput = document.onselectionchange = report;
note.addEventListener('compositionstart', () => { starts++; report(); });
note.addEventListener('compositionend', () => { ends++; report(); });
note.onfocus = secret.onfocus = report;
</script>""")
            return
        if self.path == "/done-detached":
            return self.page("window", """
<a style="position:fixed;inset:0" href="/done-reference" target="_blank">Reference</a>""")
        if self.path == "/link-clicks":
            return self.page("Links", """
<style>h2{display:none}body{margin:0}a,button{display:block;width:300px;height:60px;margin:0}</style>
<a href="/done-control">Control</a>
<a href="/done-middle">Middle</a>
<a href="/done-blank" target="_blank">Blank</a>
<a href="/done-handled" onclick="event.preventDefault()">Handled</a>
<a href="/done-child">Child</a>
<a href="/done-detached">Window</a>
<button onclick="window.open('/clicks/popup','login','width=480,height=350')">Sign in</button>
<a href="/done-normal">Normal</a>
<script>
let events;
onfocus = () => { if (document.title === 'popup 0 _') document.title = 'Returned'; };
for (const type of ['mousedown', 'mouseup', 'click', 'auxclick']) {
    addEventListener(type, e => {
        if (type === 'mousedown') events = [];
        events.push(type + (e.ctrlKey ? '+ctrl' : '') + (e.shiftKey ? '+shift' : ''));
        if (type.endsWith('click')) document.title = events.join(' ');
    });
}
</script>""")
        if self.path == "/mouse-buttons":
            return self.page("Mouse buttons", """
<script>
let x = 0, y = 0;
oncontextmenu = event => event.preventDefault();
onmousedown = event => {
    x = y = 0;
    document.title = ['down', event.button, event.buttons].join(' ');
};
onmousemove = event => {
    if (!event.buttons) return;
    x += event.movementX;
    y += event.movementY;
    document.title = ['move', event.buttons, x, y].join(' ');
};
onmouseup = event => {
    document.title = ['up', event.button, event.buttons, x, y].join(' ');
};
</script>""")
        if self.path in ("/clicks", "/clicks/popup"):
            return self.page("Clicks", """
<style>h2{display:none}body{margin:0;font:60px/100px monospace}button{width:240px;height:100px}</style>
<div id=text>alpha bravo</div>
<button onclick="window.open('/clicks/popup', 'clicks', 'width=480,height=350')">Popup</button>
<script>
let doubles = 0;
function report() {
    const page = window.opener ? window.opener.document : document;
    page.title = [window.opener ? 'popup' : 'page', doubles, getSelection().toString().trim() || '_'].join(' ');
}
text.ondblclick = () => { doubles++; report(); };
document.onselectionchange = report;
report();
</script>""")
        if self.path == "/recovery":
            return self.recovery()
        if self.path == "/trail/slow":
            signal = Path(sys.argv[1]).with_suffix(".waiting")
            if signal.exists():
                signal.write_text("pending")
                sleep(2)
                try:
                    self.trail("Late")
                except (BrokenPipeError, ConnectionResetError):
                    pass
            else:
                signal.touch()
                self.trail("Slow")
            return
        if self.path.startswith("/trail"):
            self.trail({
                "/trail": "Start", "/trail/next": "Next", "/trail/last": "Last",
                "/trail/uncached": "Fresh", "/trail/change": "Changed",
            }.get(self.path, "Unexpected load"))
            return
        if self.path == "/worker/notifications.js":
            self.send_response(200)
            self.send_header("Content-Type", "application/javascript")
            self.end_headers()
            self.wfile.write(b"""
self.onnotificationclick = event => {
    event.notification.close();
    event.waitUntil(self.clients.matchAll({includeUncontrolled:true}).then(clients => {
        for (const client of clients)
            if (client.url.endsWith('/worker/')) client.postMessage(event.notification.data);
    }));
};
""")
            return
        if self.path == "/worker/":
            self.page("Worker", """
<script>
navigator.serviceWorker.onmessage = event => document.title = event.data;
navigator.serviceWorker.register('notifications.js')
    .then(() => navigator.serviceWorker.ready)
    .then(registration => registration.showNotification('Worker message', {data:'Worker clicked'}))
    .then(() => document.title = 'Worker shown', error => document.title = error.name);
</script>""")
            return
        if self.path in ("/desktop", "/desktop?watch"):
            self.page("Desktop", """
<style>h2{display:none} button{margin:0;width:270px;height:56px}</style>
<button onclick="Notification.requestPermission().then(report)">Permission</button>
<button onclick="notify()">Send</button>
<button onclick="last.close()">Close</button>
<button onclick="report('Locating');geo.getCurrentPosition(position, failure, {enableHighAccuracy:true})">Locate</button>
<button onclick="watch()">Watch</button>
<button onclick="geo.clearWatch(watchId);report('Cleared')">Clear</button>
<button onclick="geo.getCurrentPosition(position, failure, {timeout:500})">Timeout</button>
<button onclick="watch();geo.clearWatch(watchId);report('Cancelled')">Cancel</button>
<button onclick="shared()">Shared</button>
<script>
const report = t => document.title = t;
const geo = navigator.geolocation;
let watchId;
function failure(e) { report('Location error ' + e.code); }
function position(p) {
    const c = p.coords;
    report([c.latitude,c.longitude,c.accuracy,p.timestamp,c.speed === null].join(' '));
}
function shared() {
    let first = 0;
    geo.getCurrentPosition(p => { first += p.coords.latitude; }, failure);
    watchId = geo.watchPosition(p => {
        if (p.coords.latitude !== 11) return;
        geo.clearWatch(watchId);
        report('Shared ' + first);
    }, failure);
}
function watch() {
    let n = 0;
    watchId = geo.watchPosition(p => {
        n++;
        if (n === 3 && location.hash === '#cross-tree') report('Background ' + p.coords.latitude);
        if (n <= 2 || document.title === 'Cleared') report('Watch ' + n + ' ' + p.coords.latitude);
    }, failure);
}
let last, count = 0;
function notify() {
    const n = last = new Notification("Message " + ++count, {body:"<i>Tea & cake</i>",tag:" inbox "});
    n.onclick = () => {
        report('Clicked ' + count);
        n.close();
        if (count === 1 && location.hash === '#cross-tree') {
            document.addEventListener('visibilitychange', () => {
                if (document.hidden) notify();
            }, {once:true});
        }
    };
    n.onshow = () => report('Shown ' + count);
    n.onerror = () => report('Blocked ' + count);
    n.onclose = () => { if (last === n && !document.title.startsWith('Clicked')) report('Closed ' + count); };
}
</script>""")
            return
        if self.path == "/call":
            self.page("Call", """
<script>
let stream;
onclick = async () => {
    if (stream?.active) {
        stream.getAudioTracks()[0].stop();
        document.title = 'Camera only';
        return;
    }
    try {
        stream = await navigator.mediaDevices.getUserMedia({video:location.hash !== '#mic', audio:true});
        for (const track of stream.getTracks())
            track.onended = () => document.title = 'Capture stopped';
        document.title = 'Live';
    } catch (e) { document.title = e.name; }
};
</script>""")
            return
        if self.path == "/end-track":
            for _ in range(150):
                if Path(sys.argv[1]).with_suffix(".next").exists():
                    break
                sleep(.1)
            self.page("Done", "")
            return
        if self.path == "/playlist":
            self.page("Playlist", """
<script>
function play(title) {
    const audio = new AudioContext();
    const tone = audio.createOscillator();
    tone.connect(audio.destination);
    tone.start();
    audio.resume().then(() => document.title = title);
    return audio;
}
onclick = () => {
    const first = play('First track');
    fetch('/end-track').then(async () => {
        await first.close();
        setTimeout(() => play('Next track'), 6500);
    });
};
</script>""")
            return
        if self.path in ("/radio", "/radio?second"):
            self.page("Radio", """
<script>
let radio;
onclick = async () => {
    if (radio) {
        await radio.close();
        document.title = 'Stopped';
        return;
    }
    radio = new AudioContext();
    const source = radio.createOscillator();
    source.connect(radio.destination);
    source.start();
    await radio.resume();
    document.title = location.search ? 'Second player' : 'On air';
};
</script>""")
            return
        if self.path == "/everyday":
            self.page("Everyday", """
<style>
button,a { display:block; margin:0; width:270px; height:56px }
h2 { display:none }
</style>
<a href="/target" target="_blank">Read later</a>
<button onclick="if ('PaymentRequest' in window) document.title = 'PaymentRequest';
                 else window.open('/popup','test','width=400,height=400')">Checkout</button>
<a href="/file">Download</a>
<button onclick="Notification.requestPermission().then(v=>document.title=v)">Notify</button>
<button onclick="tone()">Play</button>
<div style="position:absolute;left:420px;top:60px">
<button onclick="window.open('/plain','plain','popup')">Sign in</button>
<button onclick="window.open('','blank','popup')">Blank popup</button>
<a href="/broken">Interrupted</a>
</div>
<p>needle</p><p style="margin-top:140vh">needle</p>
<script>
oncontextmenu = e => { if (!e.target.closest('a')) e.preventDefault(); };
function zoom() { document.title = 'Zoom ' + Math.round(devicePixelRatio*100) }
onresize = zoom; zoom();
onmessage = e => { if (e.origin === location.origin) document.title = e.data; };
function tone() {
    const ctx = new AudioContext();
    const wave = ctx.createOscillator(), gain = ctx.createGain();
    gain.gain.value = 0.02;
    wave.connect(gain).connect(ctx.destination);
    wave.start();
    wave.stop(ctx.currentTime+30);
    ctx.resume().then(()=>document.title='Playing');
}
</script>""")
            return
        if self.path == "/popup":
            self.page("Popup", """<button onclick="opener.postMessage('Returned', location.origin); close()">Done</button>""")
            return
        if self.path == "/capture-devices":
            self.page("Devices", Path(__file__).with_name("src").joinpath("platform/linux/capture/devices.html").read_text())
            return
        if self.path == "/plain":
            self.page("Sign in", """
<input autofocus oninput="if(this.value===location.origin+'/file') opener.postMessage('Pasted', location.origin)">
<a href="/file">Download</a> <a href="/terms" target="_blank">Terms</a>""")
            return
        if self.path == "/broken":
            self.send_response(200)
            self.send_header("Content-Disposition", 'attachment; filename="broken.txt"')
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", "4096")
            self.end_headers()
            self.wfile.write(b"incomplete")
            return
        if self.path in ("/resize/left", "/resize/right"):
            with Path(sys.argv[1]).with_suffix(".hits").open("a") as hits:
                print(self.path, file=hits)
            self.page("Resize", """
<script>
let clicks = 0, x = 0;
function report() {
    document.title = [location.pathname.split('/').pop(), innerWidth, clicks, x].join(' ');
}
onresize = report;
onclick = event => { clicks++; x = event.clientX; report(); };
report();
</script>""")
            return
        if self.path == "/freeze":
            self.page("Awake", """
<input id="draft" autofocus autocomplete="off">
<script>
let frozen = 0, resumed = 0, ticks = 0, before = 0;
setInterval(() => ticks++, 100);
document.addEventListener("freeze", () => { frozen++; before = ticks; });
document.addEventListener("resume", () => {
    const stopped = before === ticks;
    const wake = ticks;
    resumed++;
    setTimeout(() => {
        document.title = [draft.value, frozen, resumed, stopped, ticks > wake].join(" ");
    }, 350);
});
</script>""")
            return
        if self.path == "/close":
            return self.page("Close", """
<button style="position:fixed;inset:0" onclick="window.close()">Close this page</button>
<script>document.title = [document.title, history.length, !!window.opener].join(' ')</script>""")
        if self.path in ("/live", "/live/child", "/live/edit"):
            with Path(sys.argv[1]).with_suffix(".hits").open("a") as hits:
                print("live", file=hits)
            self.page("Notebook", """
<style>input,button{position:fixed;top:80px;left:60px}
button{left:500px;width:200px}</style>
<input id="draft" autocomplete="off">
<button id="step">Add section</button>
<script>
let hiddenTick = false, checks = 0;
setTimeout(() => document.body.style.height = '4000px', 180);
onpopstate = () => { if (!location.hash) document.title = 'Returned'; };
setInterval(() => { if (document.hidden) hiddenTick = true; }, 100);
document.onclick = event => {
    if (event.target === draft) return;
    if (event.target === step) return history.pushState({}, '', '#step');
    if (location.pathname === '/live/edit') {
        document.title = [++checks, draft.value].join(' ');
        return;
    }
    const text = draft.value === 'tester' ? 'draft' : draft.value ? 'unexpected' : 'empty';
    document.title = [++checks, text, hiddenTick ? 'ran' : 'new', scrollY].join(' ');
};
</script>""")
            return
        if self.path == "/target":
            self.page("Target", "A new page")
            return
        if self.path == "/file":
            self.send_response(200)
            self.send_header("Content-Disposition", 'attachment; filename="report.txt"')
            self.send_header("Content-Type", "application/octet-stream")
            self.end_headers()
            self.wfile.write(b"Canopy download")
            return
        if self.path == "/list.txt":
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.end_headers()
            self.wfile.write(b"[Adblock Plus 2.0]\n/canopy-tracker.js$script\n")
            return
        if self.path == "/dialogs":
            return self.page("Dialogs", """
<style>
nav {position:fixed;left:40px;top:50px;display:grid;grid-auto-rows:65px;width:210px}
h2 {display:none}
</style>
<nav>
<button onclick="alert('Hello');document.title='Answered'">Alert</button>
<button onclick="document.title='Confirm '+confirm('Continue?')">Confirm</button>
<button onclick="document.title='Prompt '+prompt('Name?', 'Pat')">Prompt</button>
<button onclick="location.href='/draft'">Edit</button>
<button onclick="setTimeout(()=>{alert('Reminder');document.title='Reminder seen'},1800)">Later</button>
<button onclick="window.open('/dialogs','login','width=440,height=520')">Sign in</button>
<button onclick="alert('One line of a long message.\\n'.repeat(500))">Long</button>
</nav>
<iframe style="position:fixed;top:60px;left:255px;border:0" src="http://localhost:PORT/dialog-frame"></iframe>
""".replace('PORT', str(self.server.server_port)))
        if self.path == "/dialog-frame":
            return self.page("Frame", """<button style="position:fixed;inset:0"
onclick="alert('From the frame')">Frame</button>""")
        if self.path == "/draft":
            return self.page("Draft", """
<input style="position:fixed;top:50px;left:40px" oninput="document.title=this.value">
<a style="position:fixed;top:180px;left:40px" href="/target">Leave</a>
<script>onbeforeunload = e => {e.preventDefault();e.returnValue='ignore me'}</script>""")
        if self.path == "/hung":
            return self.page("Hung", """
<button style="position:fixed;inset:0" onclick="document.title='Stuck';setTimeout(()=>{for(;;);},300)">Hang</button>
<script>onbeforeunload = e => e.preventDefault()</script>""")
        if self.path.startswith("/forms"):
            return self.page("Contact", """
<form>
  <input name="destination" placeholder="Destination" autofocus>
  <input name="full" autocomplete="shipping name" placeholder="Name">
  <input name="mail" type="email" autocomplete="shipping email" placeholder="Email">
  <input name="city" autocomplete="shipping address-level2" placeholder="City">
  <input name="code" autocomplete="one-time-code" placeholder="Verification code">
  <input name="card" autocomplete="cc-number" placeholder="Card number">
  <input name="ignored" autocomplete="off" placeholder="Leave out">
  <input name="bill" autocomplete="billing email" placeholder="Billing email">
  <input name="invisible" autocomplete="shipping tel" style="opacity:0">
  <button>Submit</button>
</form>
<script>
const form = document.forms[0];
const values = () => [...form.querySelectorAll('input')].map(field => field.value || '_').join('/');
form.oninput = event => {
    if (location.pathname == '/forms/change' && event.target.name == 'full' && !event.isTrusted)
        form.elements.mail.hidden = true;
    document.title = values();
};
form.onsubmit = event => {
    event.preventDefault();
    document.title = 'Sent ' + values();
    form.reset();
};
</script>""")
        if self.path == "/dropdowns":
            return self.page("Dropdowns", """
<style>
select {position:fixed;left:40px;width:210px;height:44px;font:20px sans-serif}
option {background:#80ff80;color:black}
button {position:fixed;left:30px;top:230px}
</style>
<select style="top:60px"><option>Apple</option><option>Pear</option><option>Plum</option></select>
<button onclick="window.open('/dropdowns','sign-in','width=420,height=360')">Sign in</button>
<script>
const picker = document.querySelector('select');
const lower = picker.cloneNode(true);
lower.style = 'bottom:4px';
document.body.append(lower);
onchange = e => (window.opener || window).document.title = e.target.value;
</script>""")
        if self.path == "/upload":
            return self.page("Upload", """
<button style="position:fixed;inset:0" onclick="picker.click()">Open video</button>
<input id=picker type=file accept="video/*,.mp4" style="display:none">
<script>
picker.oncancel = () => document.title = 'Cancelled';
picker.onchange = async () => {
    const files = Array.from(picker.files);
    document.title = (await Promise.all(files.map(async file => file.name + ' ' + await file.text()))).join(', ');
    picker.multiple = true;
};
</script>""")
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
        if self.path == "/downloads":
            self.page("Downloads", """
<style>h2{display:none}a{display:block;height:56px}</style>
<a href="/known">Known size</a>
<a href="/unknown">Unknown size</a>
<a href="/file">Next file</a>
<a href="/broken">Interrupted</a>""")
            return
        if self.path in ("/known", "/unknown"):
            known = self.path == "/known"
            self.send_response(200)
            self.send_header("Content-Disposition", 'attachment; filename="report.txt"')
            self.send_header("Content-Type", "application/octet-stream")
            if known:
                self.send_header("Content-Length", str(256 * 1024))
            self.end_headers()
            port = Path(sys.argv[1])
            try:
                self.wfile.write((b"A" if known else b"B") * 65536)
                port.with_suffix("." + self.path[1:]).touch()
                for gate, count in [(".advance", 65536), (".finish", 131072)]:
                    for _ in range(600):
                        if port.with_suffix(gate).exists():
                            break
                        sleep(.05)
                    self.wfile.write((b"A" if known else b"B") * count)
            except (BrokenPipeError, ConnectionResetError):
                pass
            return
        if self.path == "/slow-file":
            self.send_response(200)
            self.send_header("Content-Disposition", 'attachment; filename="live.txt"')
            self.send_header("Content-Type", "application/octet-stream")
            body = b"Live " * 16384
            self.send_header("Content-Length", str(len(body) + 8))
            self.end_headers()
            self.wfile.write(body)
            for _ in range(150):
                if Path(sys.argv[1]).with_suffix(".finish").exists():
                    break
                sleep(.1)
            self.wfile.write(b"download")
            return
        if self.path in ("/hold-left", "/hold-right", "/hold-cancel", "/hold-other", "/hold-window"):
            name = self.path[6:]
            gate = Path(sys.argv[1]).with_suffix("." + name)
            gate.touch()
            for _ in range(600):
                if gate.with_suffix("." + name + ".release").exists():
                    break
                sleep(.1)
            self.send_response(302)
            self.send_header("Location", "/done-" + name)
            self.end_headers()
            return
        if self.path.startswith("/done-"):
            self.page(self.path[6:], '<input autofocus>')
            return
        if self.path == "/automatic":
            self.page("Armed", """<script>
            async function check() {
                if (await (await fetch('/trigger')).text() === 'yes') location.replace('/done-auto');
                else setTimeout(check, 150);
            }
            check();
            </script>""")
            return
        if self.path == "/trigger":
            self.send_response(200)
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(b"yes" if Path(sys.argv[1]).with_suffix(".go").exists() else b"no")
            return
        if self.path == "/slow":
            Path(sys.argv[1]).with_suffix(".loading").touch()
            sleep(4)
            try:
                self.page("Uncancelled", "")
            except ConnectionError:
                pass
            return
        if self.path == "/password" or self.path.startswith("/passkey/"):
            prompt = """
navigator.credentials.get({publicKey: {challenge: crypto.getRandomValues(new Uint8Array(32))}})
    .catch(error => document.title = error.name);
"""
            if self.path != "/password":
                if not hasattr(self.server, "passkeys"):
                    fixture = runpy.run_path(str(Path(__file__).parent / "cef/tests/passkeys.py"))
                    self.server.passkeys = fixture["RelyingParty"](f"http://localhost:{self.server.server_port}")
                path, _, visit = self.path.partition("?")
                prompt = self.server.passkeys.page(path.split("/")[-1], visit)
            return self.page("Password", """
<style>
button { position:fixed; left:60px; top:240px }
label { position:fixed; left:60px; top:320px; font:14px sans-serif }
input[type=checkbox] { display:inline; margin:0 6px 0 0; vertical-align:middle }
</style>
<form method=post action="/remember">
  <input type=hidden name=user value=tester autocomplete=username>
  <input type=password name=pass autocomplete=current-password autofocus>
  <button>Sign in</button>
  <label><input type=checkbox name=rememberMe value=true>Stay signed in</label>
</form>
<script>
""" + prompt + """
document.forms[0].rememberMe.onchange = event => {
    document.title = event.target.checked ? "Checked" : "Unchecked";
};
</script>""")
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
if (location.pathname == '/password-only') {
  form.user.type = 'hidden';
  form.user.value = 'tester';
  form.pass.autofocus = true;
}
if (['/password-only', '/new', '/other', '/script-click'].includes(location.pathname)) {
  form.pass.onkeydown = event => {
    if (event.key == 'ArrowDown') document.title = 'Page received Down';
  };
}
if (location.pathname == '/script-click') {
  window.addEventListener('load', () => {
    form.pass.focus();
    form.pass.click();
  });
}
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
        if self.path.startswith("/form-tabs/"):
            return self.form_tab()
        if self.path.startswith("/passkey/"):
            try:
                result = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                path, _, visit = self.path.partition("?")
                self.server.passkeys.complete(path.split("/")[-1], result, visit)
            except Exception:
                self.send_error(400)
                return
            self.send_response(204)
            self.end_headers()
            return
        fields = parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode())
        if self.path == "/recovery":
            return self.recovery()
        if self.path == "/trail/redirect":
            self.send_response(303)
            self.send_header("Location", "/trail")
            self.end_headers()
            return
        if self.path in ("/trail", "/trail/uncached"):
            self.trail("Result")
            return
        accepted = [
            {"user": ["tester"], "pass": ["sample-test-login"]},
            {"user": ["tester"], "pass": ["updated-test-login"]},
        ]
        if self.path == "/remember" and fields == {**accepted[0], "rememberMe": ["true"]}:
            return self.page("Stay signed in", "")
        if self.path != "/submit" or fields not in accepted:
            self.page("Rejected", "<input type=password>")
            return
        self.page("Welcome", "<script>localStorage.user='yes'</script>", signed_in=True)


site, other = (ThreadingHTTPServer(("127.0.0.1", 0), Login) for _ in range(2))
Thread(target=other.serve_forever, daemon=True).start()
Path(sys.argv[1]).write_text(f"{site.server_port} {other.server_port}\n")
site.serve_forever()
