# Builds and installs Telemeta. Needs cargo, GTK 4.12 and libadwaita 1.5 or newer.
#
#   make                              build
#   make install PREFIX=~/.local      install for one person (default: /usr/local)
#   make uninstall PREFIX=~/.local
#
# Packages for each system are made by the scripts in packaging/ (see its README).

PREFIX ?= /usr/local
DESTDIR ?=
CARGO ?= cargo
CARGOFLAGS ?= --locked
APP_ID := io.github.nykouu.Telemeta
SHARE := $(DESTDIR)$(PREFIX)/share
ICONS := $(SHARE)/icons/hicolor
ICON_SIZES := 64 128 256 512

all:
	$(CARGO) build --release $(CARGOFLAGS)

install: all
	install -Dm755 target/release/telemeta $(DESTDIR)$(PREFIX)/bin/telemeta
	install -Dm644 data/$(APP_ID).desktop $(SHARE)/applications/$(APP_ID).desktop
	install -Dm644 data/$(APP_ID).metainfo.xml $(SHARE)/metainfo/$(APP_ID).metainfo.xml
	install -Dm644 crates/telemeta/data/icon.svg $(ICONS)/scalable/apps/$(APP_ID).svg
	for s in $(ICON_SIZES); do \
		install -Dm644 data/icons/hicolor/$${s}x$${s}/apps/$(APP_ID).png $(ICONS)/$${s}x$${s}/apps/$(APP_ID).png || exit 1; \
	done

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/telemeta
	rm -f $(SHARE)/applications/$(APP_ID).desktop
	rm -f $(SHARE)/metainfo/$(APP_ID).metainfo.xml
	rm -f $(ICONS)/scalable/apps/$(APP_ID).svg
	for s in $(ICON_SIZES); do rm -f $(ICONS)/$${s}x$${s}/apps/$(APP_ID).png; done

.PHONY: all install uninstall
