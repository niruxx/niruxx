# cargo strips the program itself
%global debug_package %{nil}

Name:           flamenco-edit
Version:        0.2.0
Release:        1%{?dist}
Summary:        Quill, a small Wayland text editor in Flamenco's black and purple
# the app: no license chosen yet; bundled fonts: Material Symbols (Apache-2.0), Google Sans (OFL-1.1)
License:        LicenseRef-Unknown AND Apache-2.0 AND OFL-1.1
URL:            https://github.com/niruxx/flamenco-edit
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  cargo >= 1.88
BuildRequires:  gcc
BuildRequires:  wayland-devel
BuildRequires:  mesa-libEGL-devel
BuildRequires:  libxkbcommon-devel
BuildRequires:  desktop-file-utils

Requires:       hicolor-icon-theme
Requires:       libglvnd-gles
Recommends:     hunspell
Recommends:     git-core
Recommends:     polkit
Recommends:     glib2
Suggests:       cups-client
Suggests:       matugen

%description
A text and code editor for Flamenco Shell and the Umbriel compositor, written in
Rust straight on Wayland and OpenGL ES. It follows the shell's look live, and has
tabs, split view, find in files, several carets, folding, git marks, spell
checking, printing and a Markdown preview.

%prep
%autosetup

%build
cargo build --release --locked

%check
cargo test --release --locked
desktop-file-validate %{buildroot}%{_datadir}/applications/%{name}.desktop

%install
install -Dm755 target/release/%{name} %{buildroot}%{_bindir}/%{name}
install -Dm644 data/%{name}.desktop -t %{buildroot}%{_datadir}/applications
install -Dm644 data/%{name}.svg -t %{buildroot}%{_datadir}/icons/hicolor/scalable/apps
install -Dm644 data/fonts/*.txt -t %{buildroot}%{_datadir}/licenses/%{name}

%files
%doc README.md data/config.example.toml
%{_datadir}/licenses/%{name}/
%{_bindir}/%{name}
%{_datadir}/applications/%{name}.desktop
%{_datadir}/icons/hicolor/scalable/apps/%{name}.svg

%changelog
* Mon Dec 28 2026 niruxxdaboi - 0.2.0-1
- First Fedora package
