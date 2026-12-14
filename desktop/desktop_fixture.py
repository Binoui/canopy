import sys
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
root = "/org/freedesktop/portal/desktop"
mode = Path(sys.argv[2])
sessions = {}


class Session(dbus.service.Object):
    @dbus.service.method("org.freedesktop.portal.Session", in_signature="", out_signature="")
    def Close(self):
        print("stopped", flush=True)
        self.remove_from_connection()


class Request(dbus.service.Object):
    @dbus.service.signal("org.freedesktop.portal.Request", signature="ua{sv}")
    def Response(self, status, results):
        pass


class Portal(dbus.service.Object):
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
