# Developer tasks that are not `cargo` one-liners.
#
#   make docs-screenshots                      build hexe, regenerate every screenshot
#   make docs-screenshots HEXE_BIN=/path/hexe  use a prebuilt binary (no build)
#   make docs-screenshots ONLY="recast help"   only these scenes
#
# The screenshots are generated, never edited: scenes live in
# docs/site/shots/<section>.toml (format: docs/site/shots/README.md).

CARGO ?= cargo
# Empty: build the debug binary (without debug info, which keeps it small)
# and use it. Set it to skip the build.
HEXE_BIN ?=
# One scene file per docs section. Without ONLY the old pictures are removed
# first, so a deleted scene leaves no stale picture behind. With ONLY, name
# the one file the scenes are in: SHOTS_SCENES=docs/site/shots/proxy.toml.
SHOTS_SCENES ?= $(sort $(wildcard docs/site/shots/*.toml))
SHOTS_OUT ?= docs/site/assets/shots
# Scene names to run (space separated); empty runs all of them.
ONLY ?=

DOCS_HEXE := $(if $(HEXE_BIN),$(HEXE_BIN),target/debug/hexe)

.PHONY: docs-screenshots docs-screenshots-bin

docs-screenshots: docs-screenshots-bin
ifeq ($(strip $(ONLY)),)
	mkdir -p $(SHOTS_OUT)
	find $(SHOTS_OUT) -maxdepth 1 -name '*.svg' -delete
endif
	@set -e; for f in $(SHOTS_SCENES); do echo "== $$f"; \
	  $(DOCS_HEXE) docs-shots --scenes $$f --out $(SHOTS_OUT) $(foreach s,$(ONLY),--only $(s)); done
	@echo "docs-screenshots: $$(ls $(SHOTS_OUT) | wc -l) images in $(SHOTS_OUT)"

docs-screenshots-bin:
ifeq ($(strip $(HEXE_BIN)),)
	CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 $(CARGO) build -p hexe-tui --bin hexe -p hexe-oracle --bin hexe-oracle
endif

# The reference pages of the docs site (key bindings, config, command line),
# generated from the source: never edit docs/site/reference/{keybindings,config,cli}.md.
.PHONY: docs-reference docs-reference-check
docs-reference:
	python3 scripts/gen-docs-reference.py

docs-reference-check:
	python3 scripts/gen-docs-reference.py --check

# Short looping clips for flows where motion matters (docs/site/clips/*.tape),
# recorded with VHS (needs vhs, ttyd and ffmpeg on PATH) against the example
# project. Without VHS this prints a note and does nothing: the pages carry
# still sequences of the same flows, so they stay complete.
DOCS_TAPES := $(filter-out docs/site/clips/settings.tape,$(sort $(wildcard docs/site/clips/*.tape)))
.PHONY: docs-clips
docs-clips: docs-screenshots-bin
	@if command -v vhs >/dev/null && command -v ttyd >/dev/null && command -v ffmpeg >/dev/null; then \
	  set -e; mkdir -p docs/site/assets/clips; \
	  for t in $(DOCS_TAPES); do echo "== $$t"; HEXE_BIN=$(DOCS_HEXE) VHS_NO_SANDBOX=$${VHS_NO_SANDBOX:-true} vhs $$t; done; \
	else echo "docs-clips: vhs, ttyd or ffmpeg not found; clips not regenerated (the pages keep their stills)"; fi

# Everything the docs site needs from this repo.
.PHONY: docs-assets
docs-assets: docs-reference docs-screenshots docs-clips
