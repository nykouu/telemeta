# Telemeta

Matches episode files to the order that Plex expects, which is that of [TMDB](https://www.themoviedb.org),
and renames them. For Linux, with GTK 4 and libadwaita.

Open a folder: one show, a whole library, or a pile of downloads. Telemeta finds the shows in it and which
episode each file is. Nothing is renamed until you say so, and every rename can be undone, also after a restart.

## How files are matched

The number in a file name is only a hint, because discs, streaming services and other databases count
differently. All files of a show are matched together, so two files never get the same episode.

1. The title in the file name, or the date
2. The running time, read from the video
3. The files around it, when they are all off by the same amount
4. The number

Matches that rest on too little are marked, and are not renamed until you confirm them.

## Other episode orders

TMDB also has *episode groups*, which put the episodes of a show in another order, such as that of its DVDs or its
story arcs. *Episode Order* beside the season lets you name the files of a show in one of them. The choice is
remembered for each show.

Plex does not know these groups. Choose one only if you set the show to the same order from TheTVDB in Plex, or use
another player. Files that are numbered in such an order now are found without choosing it, by their titles. If their
names have no titles, set *Files Are Numbered In* to the order they follow.

## What is renamed

Files whose number or folder is wrong, to `Show (Year)/Season 02/Show (Year) - S02E04 - Title.mkv`. Subtitles
and pictures with the same name go along. Show and season folders that exist keep their names. Turn on *Rename
Every File* in Preferences to give the other files such names too.

Folders on a NAS work too: Telemeta connects network shares through GNOME, and opens a video only when its name does
not settle which episode it is.

A file is never replaced. If one file cannot be moved, those before it are moved back.

## Installing

[Releases](https://github.com/nykouu/telemeta/releases) have packages for Arch, Ubuntu 24.04+, Debian 13+, Fedora 43+
and openSUSE Tumbleweed, a Flatpak, and an AppImage for everything else. [`packaging/README.md`](packaging/README.md)
says how they are made and released.

## Building

Needs a C compiler, Rust 1.92, and the development files of GTK 4.12 and libadwaita 1.5 or newer.

    cargo run --release
    make install PREFIX=~/.local

Telemeta begins by asking for a TMDB key, which is free with an account: <https://www.themoviedb.org/settings/api>.
It is kept in `~/.config/telemeta/config.json`, which only you can read. The Flatpak
keeps it in `~/.var/app/io.github.nykouu.Telemeta/config/telemeta`.

`crates/telemeta-core` holds everything but the interface, and can be used by other programs.

## License

GPL-3.0-or-later. This product uses the TMDB API but is not endorsed or certified by TMDB.
