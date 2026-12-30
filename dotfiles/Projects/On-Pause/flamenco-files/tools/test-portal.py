"""Run after cargo build with dbus-run-session -- python3 tools/test-portal.py."""
import os
from pathlib import Path
import subprocess
import tempfile
import time
from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
service = "org.freedesktop.impl.portal.desktop.flamenco"
base = "/org/freedesktop/portal/desktop"
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    folder = home / "test"
    folder.mkdir()
    (folder/"first.txt").touch()
    (folder/"photo.png").touch()
    env = dict(os.environ, HOME=tmp, PATH=str(Path("target/debug").absolute())+":"+os.environ["PATH"],
               XDG_CONFIG_HOME=tmp+"/config", XDG_DATA_HOME=tmp+"/data", XDG_CACHE_HOME=tmp+"/cache",
               FLAMENCO_FILES_HEADLESS="1000x720@1")
    def run(method, script, **opts):
        env["FLAMENCO_FILES_SCRIPT"] = "wait 400; "+script+"; wait 400; quit"
        proc = subprocess.Popen(["data/flamenco-files-portal"],env=env)
        try:
            subprocess.run(["gdbus","wait","--session","--timeout","3",service],check=True)
            opts["current_folder"] = GLib.Variant("ay",bytes(folder)+b"\0")
            args = GLib.Variant("(osssa{sv})",(base+"/request/test/1","org.example.Test","","Test",opts))
            if script == "wait 5000":
                result = []
                loop = GLib.MainLoop()
                def finished(connection, response):
                    result.append(connection.call_finish(response).unpack())
                    loop.quit()
                bus.call(service,base,"org.freedesktop.impl.portal.FileChooser",method,args,None,0,8000,None,finished)
                for retry in range(30):
                    try:
                        bus.call_sync(service,base+"/request/test/1","org.freedesktop.impl.portal.Request","Close",None,None,0,3000,None)
                        break
                    except GLib.Error as e:
                        if retry == 29 or not e.matches(Gio.dbus_error_quark(), Gio.DBusError.UNKNOWN_METHOD):
                            raise
                        time.sleep(.02)
                loop.run()
                return result[0]
            return bus.call_sync(service,base,"org.freedesktop.impl.portal.FileChooser",method,args,None,0,8000,None).unpack()
        finally:
            proc.terminate()
            proc.wait()
    code, result = run("OpenFile","key ctrl+a; key enter",filters=GLib.Variant("a(sa(us))",[("Text",[(0,"*.txt")])]))
    assert code == 0 and result["uris"] == [(folder/"first.txt").as_uri()], (code,result)
    code, result = run("OpenFile","key ctrl+a; key enter",multiple=GLib.Variant("b",True))
    assert code == 0 and len(result["uris"]) == 2, (code,result)
    code, result = run("SaveFile","key enter; wait 200; key enter",current_name=GLib.Variant("s","new.txt"))
    assert code == 0 and result["uris"] == [(folder/"new.txt").as_uri()], (code,result)
    code, result = run("SaveFiles","key enter",files=GLib.Variant("aay",[b"first.txt\0",b"new.txt\0"]))
    assert code == 0 and result["uris"] == [(folder/"first (2).txt").as_uri(),(folder/"new.txt").as_uri()], (code,result)
    assert run("OpenFile","key esc") == (1,{})
    code, result = run("OpenFile","key enter",directory=GLib.Variant("b",True),
                       choices=GLib.Variant("a(ssa(ss)s)",[("test","Check",[],"true")]))
    assert code == 0 and result["uris"] == [folder.as_uri()] and result["choices"] == [("test","true")], (code,result)
    assert run("SaveFile","key enter; wait 100; key enter; wait 100; key esc; key esc",current_name=GLib.Variant("s","first.txt")) == (1,{})
    assert run("OpenFile","wait 5000") == (1,{})
    print("Portal checks passed")
