CARGO ?= cargo
NODE ?= node
MANIFEST := server/Cargo.toml

.PHONY: start headless build test test-pwa check clean

start:
	$(CARGO) run --manifest-path $(MANIFEST)

headless:
	$(CARGO) run --manifest-path $(MANIFEST) -- --no-tray

build:
	$(CARGO) build --manifest-path $(MANIFEST)

test:
	$(CARGO) test --manifest-path $(MANIFEST)

test-pwa: build
	$(NODE) --test server/tests/pwa_acceptance.mjs

check:
	$(CARGO) clippy --manifest-path $(MANIFEST) --all-targets

clean:
	$(CARGO) clean --manifest-path $(MANIFEST)
