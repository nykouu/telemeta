# Builds and installs Telemeta. Needs cargo, GTK 4.12 and libadwaita 1.5 or newer.
#
#   make                              build
#   make install PREFIX=~/.local      install for one person (default: /usr/local)
#   make uninstall PREFIX=~/.local

PREFIX ?= /usr/local
DESTDIR ?=
CARGO ?= cargo
APP_ID := io.github.nykouu.Telemeta
SHARE := $(DESTDIR)$(PREFIX)/share

all:
	$(CARGO) build --release --locked

install: all
	install -Dm755 target/release/telemeta $(DESTDIR)$(PREFIX)/bin/telemeta
	install -Dm644 data/$(APP_ID).desktop $(SHARE)/applications/$(APP_ID).desktop
	install -Dm644 crates/telemeta/data/icon.svg $(SHARE)/icons/hicolor/scalable/apps/$(APP_ID).svg

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/telemeta
	rm -f $(SHARE)/applications/$(APP_ID).desktop
	rm -f $(SHARE)/icons/hicolor/scalable/apps/$(APP_ID).svg

.PHONY: all install uninstall
