"""GIO adapter. Only paths exported by gvfsd-fuse are passed to Files."""
import json
import sys
from gi.repository import Gio, GLib

monitor = Gio.VolumeMonitor.get()
schemes = {"sftp", "ftp", "ftps", "dav", "davs", "mtp", "gphoto2", "google-drive", "onedrive", "afc", "smb"}
volumes = {}
for volume in monitor.get_volumes():
    root = volume.get_activation_root()
    if root and root.get_uri_scheme() in schemes:
        volumes[root.get_uri()] = volume

if len(sys.argv) == 1:
    devices = {}
    for mount in monitor.get_mounts():
        root = mount.get_root()
        if root.get_uri_scheme() in schemes and root.get_path():
            devices[root.get_uri()] = [mount.get_name(), root.get_path()]
    for uri, volume in volumes.items():
        if not volume.get_mount():
            devices[uri] = [volume.get_name(), None]
    print(json.dumps(devices))
    sys.exit()

uri = sys.argv[1]
user, password, remember = json.load(sys.stdin)
file = Gio.File.new_for_uri(uri)
loop = GLib.MainLoop()
op = Gio.MountOperation()
errors = []

def authenticate(operation, message, default_user, domain, flags):
    if errors:
        operation.reply(Gio.MountOperationResult.ABORTED)
        return
    errors.append(message)
    operation.set_username(user or default_user or "")
    operation.set_password(password)
    if not user and not password and flags & Gio.AskPasswordFlags.ANONYMOUS_SUPPORTED:
        operation.set_anonymous(True)
    if remember and flags & Gio.AskPasswordFlags.SAVING_SUPPORTED:
        operation.set_password_save(Gio.PasswordSave.PERMANENTLY)
    operation.reply(Gio.MountOperationResult.HANDLED)

def done(source, result):
    try:
        if isinstance(source, Gio.Volume):
            source.mount_finish(result)
        else:
            source.mount_enclosing_volume_finish(result)
    except GLib.Error as error:
        if not error.matches(Gio.io_error_quark(), Gio.IOErrorEnum.ALREADY_MOUNTED):
            errors.append(error.message)
    finally:
        loop.quit()

op.connect("ask-password", authenticate)
if uri in volumes:
    volumes[uri].mount(Gio.MountMountFlags.NONE, op, None, done)
else:
    file.mount_enclosing_volume(Gio.MountMountFlags.NONE, op, None, done)
loop.run()
path = file.get_path()
if uri in volumes and volumes[uri].get_mount():
    path = volumes[uri].get_mount().get_root().get_path()
if not path:
    sys.exit(errors[-1] if errors else "GVFS could not export a path. Check gvfsd-fuse.")
print(json.dumps(path))
