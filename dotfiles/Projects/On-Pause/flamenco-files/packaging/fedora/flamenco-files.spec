Name:           flamenco-files
Version:        0.2.0
Release:        2%{?dist}
Summary:        Toolkit-free file manager for Flamenco Shell
# the app: no license chosen yet; bundled fonts: Material Symbols (Apache-2.0), Google Sans (OFL-1.1)
License:        LicenseRef-Unknown AND Apache-2.0 AND OFL-1.1
URL:            https://github.com/niruxx/flamenco-files
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  gcc
BuildRequires:  make
BuildRequires:  wayland-devel
BuildRequires:  mesa-libEGL-devel
BuildRequires:  libxkbcommon-devel
BuildRequires:  desktop-file-utils

Requires:       libglvnd-egl
Requires:       libglvnd-gles
Requires:       libwayland-egl
Requires:       bsdtar
Requires:       util-linux
Requires:       python3-gobject-base
Recommends:     gvfs-fuse
Recommends:     libnotify
Recommends:     udisks2
Recommends:     libsecret
Suggests:       matugen
Suggests:       ffmpegthumbnailer
Suggests:       poppler-utils
Suggests:       ripgrep
Suggests:       /usr/bin/ffmpeg

%description
A file manager written in Rust, straight on Wayland and OpenGL ES, that follows
Flamenco Shell's theme live. Tabs, grid and list views, thumbnails, Samba
servers, background copy / move with progress, trash with undo, archives,
drives and GTK bookmarks.

%prep
%autosetup

%build
%make_build

%install
%make_install PREFIX=%{_prefix}

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/%{name}.desktop

%files
%doc README.md
%{_bindir}/%{name}
%{_datadir}/applications/%{name}.desktop
%{_datadir}/icons/hicolor/scalable/apps/%{name}.svg
%{_datadir}/dbus-1/services/org.flamenco.Files.FileManager1.service
%{_datadir}/licenses/%{name}/
%{_libexecdir}/flamenco-files-portal
%{_datadir}/xdg-desktop-portal/portals/flamenco.portal
%{_datadir}/dbus-1/services/org.freedesktop.impl.portal.desktop.flamenco.service
%{_datadir}/flamenco-files/

%changelog
* Mon Dec 28 2026 niruxxdaboi <perezkyle6@gmail.com> - 0.2.0-2
- Fix a crash when dragging files or folders with certain names

* Mon Dec 28 2026 niruxxdaboi <perezkyle6@gmail.com> - 0.2.0-1
- Rebuilt in Rust without a GUI toolkit, with Samba support

* Thu Oct 15 2026 niruxxdaboi <perezkyle6@gmail.com> - 0.1.0-1
- First release
