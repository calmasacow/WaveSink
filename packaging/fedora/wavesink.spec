%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none

Name:           wavesink
Version:        1.5.1
Release:        1%{?dist}
Summary:        Per-app audio routing and independent mixes for PipeWire

License:        GPL-3.0-only
URL:            https://github.com/calmasacow/WaveSink
# Repackaged rather than built from source: the build needs network for
# cargo, which a COPR/mock buildroot does not have.
Source0:        https://github.com/calmasacow/WaveSink/releases/download/v%{version}/wavesink_%{version}_amd64.deb

ExclusiveArch:  x86_64

Provides:       sink = %{version}-%{release}
Conflicts:      sink
Obsoletes:      sink

BuildRequires:  binutils
BuildRequires:  tar
BuildRequires:  gzip

# Runtime services and dlopen'd libraries; linked libs are added automatically.
Requires:       wireplumber
Requires:       pipewire
Requires:       pipewire-pulseaudio
Requires:       hicolor-icon-theme
Requires:       libvulkan.so.1()(64bit)
Requires:       libGL.so.1()(64bit)
Requires:       libEGL.so.1()(64bit)

%description
WaveSink is a Linux-native audio routing and mixing app built on PipeWire, in the
spirit of creator mixers. Group application audio into named channels (Game,
Chat, Music, System), add hardware inputs, and route each one independently into
mixes for listening, streaming and recording.

This package repackages the official prebuilt release, linked against the
system PipeWire - no bundled libraries and no build toolchain.

%prep
# Source0 is a .deb, not a tarball: create the build dir (-c), skip the default
# unpack (-T), then peel the ar container down to its payload.
%setup -q -c -T
ar x %{SOURCE0}
tar xzf data.tar.gz

%build
# Nothing to build - the binary is prebuilt.

%install
mkdir -p %{buildroot}%{_prefix}
cp -a usr/. %{buildroot}%{_prefix}/

%files
%{_prefix}/lib/udev/rules.d/70-wavesink-elgato.rules
%{_bindir}/wavesink
%{_bindir}/wavesink-gpui
%{_datadir}/applications/wavesink.desktop
# Hidden entry the desktop portal files the global shortcuts under.
%{_datadir}/applications/us.echo.WaveSink.desktop
%{_datadir}/icons/hicolor/*/apps/wavesink.png

%changelog
* Wed Jul 15 2026 NC1107 <nickpconn@gmail.com> - 0.1.19-1
- Initial COPR packaging (repackage of the official release .deb).
