# make && sudo make install          (PREFIX=/usr/local by default)
PREFIX ?= /usr/local
CARGO_TARGET_DIR ?= target
export CARGO_TARGET_DIR
SHARE = $(DESTDIR)$(PREFIX)/share

all:
	cargo build --release --locked

# doesn't build, so nothing in target/ ends up belonging to root
install:
	install -Dm755 $(CARGO_TARGET_DIR)/release/flamenco-files $(DESTDIR)$(PREFIX)/bin/flamenco-files
	install -Dm644 data/flamenco-files.desktop $(SHARE)/applications/flamenco-files.desktop
	install -Dm644 data/flamenco-files.svg $(SHARE)/icons/hicolor/scalable/apps/flamenco-files.svg
	install -d $(SHARE)/dbus-1/services
	sed 's|/usr/bin|$(PREFIX)/bin|' data/org.flamenco.Files.FileManager1.service > $(SHARE)/dbus-1/services/org.flamenco.Files.FileManager1.service
	chmod 644 $(SHARE)/dbus-1/services/org.flamenco.Files.FileManager1.service
	install -Dm755 data/flamenco-files-portal $(DESTDIR)$(PREFIX)/libexec/flamenco-files-portal
	install -Dm644 data/flamenco.portal $(SHARE)/xdg-desktop-portal/portals/flamenco.portal
	sed 's|/usr/libexec|$(PREFIX)/libexec|' data/org.freedesktop.impl.portal.desktop.flamenco.service > $(SHARE)/dbus-1/services/org.freedesktop.impl.portal.desktop.flamenco.service
	install -Dm644 -t $(SHARE)/flamenco-files/launcher data/launcher/flamenco-files.patch
	install -Dm644 -t $(SHARE)/licenses/flamenco-files data/fonts/*.txt

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/libexec/flamenco-files-portal $(SHARE)/xdg-desktop-portal/portals/flamenco.portal
	rm -f $(SHARE)/dbus-1/services/org.freedesktop.impl.portal.desktop.flamenco.service $(SHARE)/flamenco-files/launcher/flamenco-files.patch
	rm -f $(DESTDIR)$(PREFIX)/bin/flamenco-files $(SHARE)/applications/flamenco-files.desktop
	rm -f $(SHARE)/icons/hicolor/scalable/apps/flamenco-files.svg
	rm -f $(SHARE)/dbus-1/services/org.flamenco.Files.FileManager1.service
	rm -rf $(SHARE)/licenses/flamenco-files

.PHONY: all install uninstall
