import dbus, dbus.service, dbus.mainloop.glib, sys
from pathlib import Path
from gi.repository import GLib

dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
name = dbus.service.BusName("org.freedesktop.portal.Desktop", bus=bus)
folder = Path(sys.argv[1])
selections = iter(sys.argv[2:])


class Portal(dbus.service.Object):
    @dbus.service.method("org.freedesktop.DBus.Properties", in_signature="ss", out_signature="v")
    def Get(self, interface, prop):
        return dbus.UInt32(4)

    def respond(self, sender, options, filenames):
        client = sender[1:].replace(".", "_")
        path = f"/org/freedesktop/portal/desktop/request/{client}/{options['handle_token']}"

        def done():
            msg = dbus.lowlevel.SignalMessage(path, "org.freedesktop.portal.Request", "Response")
            uris = dbus.Array([(folder / name).as_uri() for name in filenames], signature="s")
            msg.append(0 if uris else 1, {"uris": uris}, signature="ua{sv}")
            bus.send_message(msg)

        GLib.timeout_add(200, done)
        return path

    @dbus.service.method("org.freedesktop.portal.FileChooser", in_signature="ssa{sv}", out_signature="o", sender_keyword="sender")
    def OpenFile(self, window, title, options, sender):
        files = next(selections).split(",")
        if files == [""]:
            files = []
        if len(files) > 1 and not options.get("multiple"):
            raise ValueError("Expected a multi-file prompt")
        return self.respond(sender, options, files)

    @dbus.service.method("org.freedesktop.portal.FileChooser", in_signature="ssa{sv}", out_signature="o", sender_keyword="sender")
    def SaveFile(self, window, title, options, sender):
        return self.respond(sender, options, ["saved.csv"])


portal = Portal(name, "/org/freedesktop/portal/desktop")
(folder / "ready").touch()
GLib.MainLoop().run()
