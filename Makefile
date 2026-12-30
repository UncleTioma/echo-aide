# Echo (Rust). Same targets as the old Echo's Makefile where they make sense.
# Needs GNU make (Git Bash / MSYS) and cargo on PATH.
#
#   make            stop Echo, build release, start a full Echo (taskbar, app bar, hotkeys, tray)
#   make RUN_ARGS=--try  same, but a trial run: no app bar, tray, taskbar or keyboard hook
#   make test       all workspace tests
#   make check      tests + clippy, as before a merge
#   make bump VERSION=0.51.1   write the version into Cargo.toml and Cargo.lock
#   make publish-dry   build the release files, upload nothing
#   make publish-test  the same into the test channel on GitHub (prerelease "test")
#   make publish       push the tag v<version>; GitHub builds a draft release. Asks first
#   make test-release  check the release scripts
#                   dry and test take VERSION=0.51.1 NOTES="..." or NOTES_FILE=notes.txt, all take PUBLISH_ARGS
#   make render VIEW=chat [OUT=render/chat.png] [ARGS="light uk scale=1.5"]

.PHONY: all build fast dev start stop restart test test-crate lint check render measure size clean bump publish publish-test publish-dry test-release

TARGET_DIR ?= target
export CARGO_TARGET_DIR := $(TARGET_DIR)
EXE := $(TARGET_DIR)/release/echo-aide.exe
# --try runs beside an installed Echo and leaves its data alone. Empty = a full Echo.
RUN_ARGS ?=

VIEW ?= bar
OUT ?= render/$(VIEW).png
ARGS ?=
CRATE ?= echo-core

all: stop build start

build:
	cargo build --release -p echo-app

# Quicker optimised build for local tries (profile "fast" in Cargo.toml).
fast:
	cargo build --profile fast -p echo-app

dev:
	cargo run -p echo-app -- --try

# Asks every running Echo (normal and --try) to quit; nothing happens if none runs.
stop:
	-"$(EXE)" --quit

start:
	powershell.exe -NoProfile -Command "Start-Process -FilePath '$(EXE)'$(if $(strip $(RUN_ARGS)), -ArgumentList '$(RUN_ARGS)')"

restart: stop start

test:
	cargo test --workspace

test-crate:
	cargo test -p $(CRATE)

lint:
	cargo clippy --workspace --all-targets -- -D warnings

check: test lint

render: build
	mkdir -p $(dir $(OUT))
	"$(EXE)" --render $(VIEW) $(OUT) $(ARGS)

# docs/release.md. The text of NOTES must not pass through make: it turns Cyrillic into "????".
POWERSHELL = powershell.exe -NoProfile -ExecutionPolicy Bypass -File
PUBLISH = $(POWERSHELL) scripts/publish_release.ps1 $(if $(VERSION),-Version $(VERSION)) \
	$(if $(NOTES),-NotesFromMake) $(if $(NOTES_FILE),-NotesFile "$(NOTES_FILE)") $(PUBLISH_ARGS)

bump:
	$(PUBLISH) -To bump

publish:
	$(PUBLISH) -To github

publish-test:
	$(PUBLISH) -To test

publish-dry:
	$(PUBLISH) -To dry

test-release:
	$(POWERSHELL) scripts/test_release.ps1

measure:
	powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/measure.ps1 -Name echo-aide -Seconds 60

size: build
	@ls -l "$(EXE)"

clean:
	cargo clean
