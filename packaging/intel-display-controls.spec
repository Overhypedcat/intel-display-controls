%global app_id com.overhypedcat.IntelDisplayControls
%global debug_package %{nil}

Name:           intel-display-controls
Version:        0.1.0
Release:        1%{?dist}
Summary:        Every picture setting of Intel graphics for GNOME on Wayland
License:        GPL-3.0-or-later
URL:            https://github.com/Overhypedcat/intel-display-controls
Source0:        %{name}-%{version}.tar.gz
ExclusiveArch:  x86_64

BuildRequires:  cargo
BuildRequires:  gcc
BuildRequires:  pkgconfig(gtk4)
BuildRequires:  pkgconfig(libadwaita-1)
BuildRequires:  desktop-file-utils
BuildRequires:  systemd-rpm-macros
Requires:       gnome-shell
Requires:       systemd

%description
Changes saturation, hue, warmth, brightness, contrast, gamma and the signal
settings of each monitor connected to Intel graphics. A small system service
applies the settings and restores them at login.

%prep
%autosetup

%build
# The package is public: no paths of the computer it is built on.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
cargo build --release --locked

%check
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
cargo test --release --locked
desktop-file-validate packaging/%{app_id}.desktop

%install
target=${CARGO_TARGET_DIR:-target}/release
install -Dm755 $target/intel-display-controls %{buildroot}%{_bindir}/intel-display-controls
install -Dm755 $target/intel-display-controls-service %{buildroot}%{_libexecdir}/intel-display-controls-service
install -Dm644 packaging/intel-display-controls.service %{buildroot}%{_unitdir}/intel-display-controls.service
install -Dm644 packaging/%{app_id}.conf %{buildroot}%{_datadir}/dbus-1/system.d/%{app_id}.conf
install -Dm644 packaging/%{app_id}.service %{buildroot}%{_datadir}/dbus-1/system-services/%{app_id}.service
install -Dm644 packaging/%{app_id}.desktop %{buildroot}%{_datadir}/applications/%{app_id}.desktop
install -Dm644 packaging/%{app_id}.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg

%post
# Works at once after a double click on the package, without a restart.
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || :
    systemctl reload dbus.service || :
    if [ $1 -eq 1 ]; then
        systemctl enable --now intel-display-controls.service || :
    else
        systemctl restart intel-display-controls.service || :
    fi
fi

%preun
%systemd_preun intel-display-controls.service

%postun
%systemd_postun intel-display-controls.service
if [ $1 -eq 0 ]; then
    rm -rf %{_sharedstatedir}/intel-display-controls
fi

%files
%license LICENSE
%doc README.md
%{_bindir}/intel-display-controls
%{_libexecdir}/intel-display-controls-service
%{_unitdir}/intel-display-controls.service
%{_datadir}/dbus-1/system.d/%{app_id}.conf
%{_datadir}/dbus-1/system-services/%{app_id}.service
%{_datadir}/applications/%{app_id}.desktop
%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
