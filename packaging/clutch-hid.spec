# Fedora / COPR package. Needs network access during %%build (cargo fetches crates).
%global debug_package %{nil}

Name:           clutch-hid
Version:        0.1.0
Release:        1%{?dist}
Summary:        Configure Logitech HID++ mice and keyboards
License:        GPL-3.0-or-later
URL:            https://github.com/DavyA/clutch
Source0:        %{url}/archive/v%{version}/clutch-%{version}.tar.gz

BuildRequires:  cargo >= 1.88
BuildRequires:  rust >= 1.88
BuildRequires:  gcc
BuildRequires:  pkgconfig(webkit2gtk-4.1)
BuildRequires:  pkgconfig(libsoup-3.0)
BuildRequires:  systemd-rpm-macros
Requires:       hicolor-icon-theme
Recommends:     bluez
Recommends:     libnotify
Recommends:     polkit

%description
Clutch configures HID++ mice and keyboards (MX Master, MX Anywhere, MX Keys and
more) over Bolt and Unifying receivers, Bluetooth and USB: gestures and a
trackpad-like smooth swipe, button remapping with per-app profiles, DPI,
SmartShift, wheels, keyboard backlight, Easy-Switch and pairing. A small
user service keeps settings applied; the window is a client for it.

%prep
%autosetup -n clutch-%{version}

%build
cargo build --release --locked -p clutchd -p clutch-ui

%install
packaging/stage.sh %{buildroot}

%check
cargo test --release --locked -p clutch-hidpp -p clutchd

%post
%systemd_user_post clutchd.service
%udev_rules_update
udevadm trigger --subsystem-match=hidraw --subsystem-match=misc --action=change >/dev/null 2>&1 || :

%preun
%systemd_user_preun clutchd.service

%postun
%udev_rules_update

%files
%license LICENSE
%doc README.md docs/reference.md
%{_bindir}/clutchd
%{_bindir}/clutch-ui
%{_userunitdir}/clutchd.service
%{_userpresetdir}/80-clutch.preset
%{_udevrulesdir}/70-clutch.rules
%{_datadir}/applications/io.github.DavyA.Clutch.desktop
%{_metainfodir}/io.github.DavyA.Clutch.metainfo.xml
%{_datadir}/icons/hicolor/512x512/apps/clutch.png
%{_datadir}/gnome-shell/extensions/clutch-focus@clutch.dev/

%changelog
* Fri Dec 04 2026 DavyA <7724359+DavyA@users.noreply.github.com> - 0.1.0-1
- First release
