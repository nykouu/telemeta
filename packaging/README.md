# Packaging Telemeta

Laid out like Blendhub's and Pictogram's `packaging/`, with the same scripts
and workflow jobs.

| System | Package | Built on | Tested on |
|---|---|---|---|
| Arch Linux and derivatives | `.pkg.tar.zst` | Arch | Arch |
| Ubuntu 24.04+, Debian 13+ | `.deb` | Ubuntu 24.04 | Ubuntu 24.04, Debian 13, newest Ubuntu |
| Fedora 43+ | `.fc43.rpm` | Fedora 43 | Fedora 43, newest Fedora |
| openSUSE Tumbleweed | `.suse.rpm` | Tumbleweed | Tumbleweed |
| Anything with Flatpak | `.flatpak` (x86_64, aarch64) | GNOME 50 runtime | builds only |
| Anything else with glibc | AppImage | Arch | Ubuntu 22.04 |

"Tested" means installed on a fresh system, asked for its version, and started
under a virtual display. No files are renamed there; `cargo test` covers that.

## Releasing

```sh
packaging/bump-version.sh 0.2.0 "One-line summary"
git commit -am "Release 0.2.0" && git push
```

Then publish a release with the new tag `v0.2.0` on GitHub's release page, or
push the tag. Either one runs `release.yml`: it checks that every file states
the same version, builds and tests every package, and adds them to the release
with `SHA256SUMS`. The release notes are `docs/releases/<version>.md` if it
exists, otherwise the one-line summary.

To try a change without releasing, push it to a branch or run **Packages**
from the Actions tab. The packages are then on the run's page.

## Building one by hand

Each `build.sh` takes `deps` (installs what the build needs, as root) or an
output folder:

```sh
packaging/arch/build.sh deps && packaging/arch/build.sh out    # Arch
packaging/deb/build.sh deps && packaging/deb/build.sh out      # Debian, Ubuntu
packaging/rpm/build.sh deps && packaging/rpm/build.sh out      # Fedora, openSUSE
flatpak-builder --user --install-deps-from=flathub --force-clean build-flatpak \
    packaging/flatpak/io.github.nykouu.Telemeta.json
packaging/ci/install-test.sh out                               # install and try it (root)
```

## Notes

- **Flatpak:** it may read and write all of your files, because a library can
  be anywhere and renaming moves files between folders. It also talks to
  GNOME's gvfs for folders on network shares. It builds offline from
  `flatpak/cargo-sources.json`; after `Cargo.lock` changes, run
  `python3 packaging/flatpak/cargo-sources.py` (CI checks this).
- **Network shares** need gvfs with its Samba part, which the packages only
  recommend.
- **Icons:** `data/icons` is drawn from `crates/telemeta/data/icon.svg` with
  `rsvg-convert -w 256 -h 256`, and so on for each size.
