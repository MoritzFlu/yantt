# Local install of YANTT for the current user (no root).
#   make install     build release binaries and install them under $(PREFIX)
#   make uninstall   remove what install put there
# PREFIX defaults to ~/.local (its bin/ is on PATH on most desktops).

PREFIX   ?= $(HOME)/.local
BINDIR   := $(PREFIX)/bin
APPSDIR  := $(PREFIX)/share/applications
ICONDIR  := $(PREFIX)/share/icons/hicolor/128x128/apps
RELEASE  := target/release

.PHONY: all build install uninstall

all: build

build:
	npm --prefix ui ci
	cd crates/app && npx --prefix ../../ui tauri build --no-bundle
	cargo build --release -p yantt-cli

install: build
	install -Dm755 $(RELEASE)/yantt $(BINDIR)/yantt
	install -Dm755 $(RELEASE)/yantt-app $(BINDIR)/yantt-app
	install -Dm644 crates/app/icons/128x128.png $(ICONDIR)/yantt.png
	mkdir -p $(APPSDIR)
	printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=YANTT' \
	  'Comment=Notes editor' 'Exec=$(BINDIR)/yantt-app' 'Icon=yantt' \
	  'Categories=Office;TextEditor;' 'Terminal=false' > $(APPSDIR)/yantt.desktop
	@echo "installed: $(BINDIR)/yantt, $(BINDIR)/yantt-app"

uninstall:
	rm -f $(BINDIR)/yantt $(BINDIR)/yantt-app $(ICONDIR)/yantt.png $(APPSDIR)/yantt.desktop
