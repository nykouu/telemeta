# SPDX-License-Identifier: GPL-3.0-or-later
# Fedora and openSUSE. Builds offline from the source tarball and a tarball of
# vendored crates; packaging/rpm/make-sources.sh makes both.

Name:           telemeta
Version:        0.1.0
Release:        1%{?dist}
Summary:        Match and rename episodes for Plex
# Telemeta is GPL-3.0-or-later; the vendored Rust crates are
# MIT/Apache-2.0/BSD/ISC/Zlib/Unicode.
License:        GPL-3.0-or-later
URL:            https://github.com/nykouu/telemeta
Source0:        %{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.xz
ExclusiveArch:  x86_64 aarch64

BuildRequires:  cargo >= 1.92
BuildRequires:  rust >= 1.92
BuildRequires:  gcc
BuildRequires:  make
BuildRequires:  pkgconfig(gtk4) >= 4.12
BuildRequires:  pkgconfig(libadwaita-1) >= 1.5
BuildRequires:  desktop-file-utils

Requires:       hicolor-icon-theme
# Folders on network shares
%if 0%{?suse_version}
Recommends:     gvfs-backend-samba
%else
Recommends:     gvfs-smb
%endif

%description
Telemeta finds out which episode each video file is, by titles, dates and
running times, and renames the files to the order of TMDB, which Plex expects.
It moves files between season folders along with their subtitles, never
replaces a file, and can undo every rename.

%prep
%autosetup -n %{name}-%{version} -a 1
mkdir -p .cargo
cat > .cargo/config.toml <<'CFG'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
CFG

%build
export RUSTFLAGS="%{?build_rustflags}"
make CARGOFLAGS="--locked --offline"

%install
make install DESTDIR=%{buildroot} PREFIX=%{_prefix} CARGOFLAGS="--locked --offline"

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.nykouu.Telemeta.desktop
%{buildroot}%{_bindir}/telemeta --version

%files
%license COPYING
%doc README.md
%{_bindir}/telemeta
%{_datadir}/applications/io.github.nykouu.Telemeta.desktop
%{_datadir}/metainfo/io.github.nykouu.Telemeta.metainfo.xml
%{_datadir}/icons/hicolor/*/apps/io.github.nykouu.Telemeta*

%changelog
* Tue Dec 29 2026 nykouu <nykouu@users.noreply.github.com> - 0.1.0-1
- First release
