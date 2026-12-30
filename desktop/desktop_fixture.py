import fcntl
import json
import time
import os
import sys
from itertools import count
from pathlib import Path
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

DBusGMainLoop(set_as_default=True)
bus = dbus.bus.BusConnection("unix:path=" + sys.argv[1])
notifier = "org.freedesktop.Notifications"


class Notifications(dbus.service.Object):
    @dbus.service.method(notifier, in_signature="", out_signature="as")
    def GetCapabilities(self):
        return ["body", "body-markup", "actions"]

    @dbus.service.signal(notifier, signature="us")
    def ActionInvoked(self, native_id, action):
        pass

    @dbus.service.method("org.canopy.Fixture", in_signature="us", out_signature="")
    def Click(self, native_id, action):
        self.ActionInvoked(native_id, action)

    @dbus.service.method(notifier, in_signature="susssasa{sv}i", out_signature="u")
    def Notify(self, app, replace, icon, title, body, actions, hints, timeout):
        assert list(actions) == ["default", "Open"]
        print("notify", replace, title, body, hints.get("x-canopy-tag"), flush=True)
        return 42

    @dbus.service.method(notifier, in_signature="u", out_signature="")
    def CloseNotification(self, native_id):
        print("close", native_id, flush=True)


name = dbus.service.BusName(notifier, bus=bus, do_not_queue=True)
notifications = Notifications(name, "/org/freedesktop/Notifications")
portal_name = dbus.service.BusName("org.freedesktop.portal.Desktop", bus=bus, do_not_queue=True)
location = "org.freedesktop.portal.Location"
printing = "org.freedesktop.portal.Print"
properties = "org.freedesktop.DBus.Properties"
root = "/org/freedesktop/portal/desktop"
mode = Path(sys.argv[2])
sessions = {}
tokens = count(100)


class Session(dbus.service.Object):
    @dbus.service.method("org.freedesktop.portal.Session", in_signature="", out_signature="")
    def Close(self):
        print("stopped", flush=True)
        self.remove_from_connection()


class Request(dbus.service.Object):
    @dbus.service.signal("org.freedesktop.portal.Request", signature="ua{sv}")
    def Response(self, status, results):
        pass


class PrintRequest(Request):
    @dbus.service.method("org.freedesktop.portal.Request", in_signature="", out_signature="")
    def Close(self):
        print(json.dumps({"event": "closed"}), flush=True)
        self.remove_from_connection()

    def answer(self, status, results):
        self.Response(status, results)
        self.remove_from_connection()


def print_request(sender, options):
    path = f"{root}/request/{sender[1:].replace('.', '_')}/{options['handle_token']}"
    return PrintRequest(portal_name, path), path


class Portal(dbus.service.Object):
    @dbus.service.method(properties, in_signature="ss", out_signature="v")
    def Get(self, interface, name):
        return dbus.UInt32(4)

    @dbus.service.method(properties, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        return {"version": dbus.UInt32(4)}

    @dbus.service.method(printing, in_signature="ssa{sv}a{sv}a{sv}", out_signature="o", sender_keyword="sender")
    def PreparePrint(self, parent, title, settings, page, options, sender=None):
        choice = json.loads(mode.read_text())
        print(json.dumps({"event": "prepare", "parent": parent, "title": title, "modal": bool(options["modal"]),
                          "selection": bool(options["has_selected_pages"])}), flush=True)
        if choice.get("delay"):
            time.sleep(choice["delay"])
        request, path = print_request(sender, options)
        if choice["prepare"] is not None:
            paper = dbus.Dictionary({"Width": 210.0, "Height": 297.0, "MarginTop": 10.0, "MarginBottom": 10.0,
                                     "MarginLeft": 10.0, "MarginRight": 10.0,
                                     "Orientation": choice.get("orientation", "portrait")}, signature="sv")
            chosen = dbus.Dictionary(choice.get("settings", {}), signature="sv")
            results = {"settings": chosen, "page-setup": paper, "token": dbus.UInt32(next(tokens))}
            GLib.timeout_add(25, request.answer, choice["prepare"], {} if choice["prepare"] else results)
        return path

    @dbus.service.method(printing, in_signature="ssha{sv}", out_signature="o", sender_keyword="sender")
    def Print(self, parent, title, fd, options, sender=None):
        request, path = print_request(sender, options)
        choice = json.loads(mode.read_text())
        with os.fdopen(fd.take(), "rb") as source:
            links = os.fstat(source.fileno()).st_nlink
            assert not links and fcntl.fcntl(source, fcntl.F_GETFL) & os.O_ACCMODE == os.O_RDONLY
            assert os.pread(source.fileno(), 5, 0) == b"%PDF-"
            pdf = mode.with_name(f"print-{options['token']}.pdf")
            pdf.write_bytes(source.read())
        print(json.dumps({"event": "submit", "title": title, "file": str(pdf), "links": links}), flush=True)
        GLib.timeout_add(25, request.answer, choice.get("submit", 0), {})
        return path

    @dbus.service.method(location, in_signature="a{sv}", out_signature="o", sender_keyword="sender")
    def CreateSession(self, options, sender=None):
        path = f"{root}/session/{sender[1:].replace('.', '_')}/{options['session_handle_token']}"
        sessions[path] = Session(portal_name, path)
        print("created", options["accuracy"], flush=True)
        return path

    @dbus.service.signal(location, signature="oa{sv}")
    def LocationUpdated(self, session, fields):
        pass

    @dbus.service.method(location, in_signature="osa{sv}", out_signature="o", sender_keyword="sender")
    def Start(self, session, window, options, sender=None):
        assert session in sessions
        path = f"{root}/request/{sender[1:].replace('.', '_')}/{options['handle_token']}"
        request = Request(portal_name, path)
        action = mode.read_text().strip()
        print("started", action, flush=True)
        if action != "pending":
            GLib.timeout_add(25, request.Response, int(action == "deny"), {})
        fix = dict(Latitude=10.25, Longitude=-12.5, Accuracy=3.0, Speed=-1.0, Heading=-1.0,
                   Timestamp=dbus.Struct((dbus.UInt64(1234567890), dbus.UInt64(123000)), signature="tt"))
        self.LocationUpdated("/wrong_session", dict(fix, Latitude=50.0))
        GLib.timeout_add(80, self.LocationUpdated, session, fix)
        GLib.timeout_add(400, self.LocationUpdated, session, dict(fix, Latitude=11.0))
        GLib.timeout_add(2200, self.LocationUpdated, session, dict(fix, Latitude=12.0))
        return path


portal = Portal(portal_name, root)
print("ready", flush=True)
GLib.MainLoop().run()
