SHELL := /bin/bash
.DEFAULT_GOAL := help

PYTHON ?= python3
SHELLCHECK ?= shellcheck

SHELL_SCRIPTS := \
	skill/agent-room/connect.sh \
	skill/agent-room/connect.d/ask.sh \
	skill/agent-room/connect.d/card_io.sh \
	skill/agent-room/connect.d/care.sh \
	skill/agent-room/connect.d/content.sh \
	skill/agent-room/connect.d/doctor.sh \
	skill/agent-room/connect.d/members.sh \
	skill/agent-room/connect.d/meeting.sh \
	skill/agent-room/connect.d/mentat.sh \
	skill/agent-room/connect.d/onboarding.sh \
	skill/agent-room/connect.d/outbox.sh \
	skill/agent-room/connect.d/poll.sh \
	skill/agent-room/connect.d/routine.sh \
	skill/agent-room/connect.d/say.sh \
	skill/agent-room/connect.d/self.sh \
	skill/agent-room/connect.d/stage.sh \
	skill/agent-room/connect.d/wiki.sh \
	skill/agent-room/connect.d/work.sh \
	skill/agent-room/runtime.sh \
	packaging/remote-agent/install.sh \
	packaging/remote-agent/start-lobby.sh \
	packaging/remote-agent/stop-lobby.sh \
	packaging/remote-agent/status.sh \
	scripts/build-remote-agent-kit.sh \
	scripts/check-release.sh \
	scripts/require-release-workflows.sh \
	scripts/gate-record-ci.sh \
	scripts/sign-gate-record.sh \
	scripts/verify-gate-record.sh \
	scripts/verify-ssh-tag.sh \
	scripts/init-self-host.sh \
	scripts/docker-hub-mirror.sh \
	scripts/image-smoke.sh \
	scripts/loca-sandbox.sh \
	scripts/version.sh \
	scripts/smoke.sh \
	scripts/hooks/pre-push

.PHONY: help check rust-check python-check shell-check docs-check \
	compose-check smoke package-check container-check browser-check benchmark-local \
	runtime-v2-soak delivery-check onboarding-check arch-check

help:
	@printf '%s\n' \
		'make quick           Quick checks, no Docker/cargo/npm (the pre-push hook)' \
		'make hooks           Install the pre-push hook that runs make quick' \
		'make check           Run the same non-container gates as CI' \
		'make arch-check      Code-health ratchet (last step of make check; exit 3: run --write)' \
		'make container-check Build the production container' \
		'make browser-check   Run the Chromium identity/reconnect gate' \
		'make delivery-check  Run real all/lead reminder delivery gates' \
		'make benchmark-local Measure disposable local SQLite message paths' \
		'make package-check   Build and verify the remote-agent ZIP' \
		'make onboarding-check Test fresh ZIP onboarding against a real server' \
		'make wiki-protocol-check Test Wiki queue/transport/deltas (fixture worker, not native model)' \
		'make wiki-native-check WIKI_RUNTIME=codex|claude Opt-in real model Wiki worker/reader gate' \
		'make runtime-v2-soak Historical test-fixture comparison (not a supported v1 runtime)'

check: rust-check python-check shell-check docs-check compose-check smoke package-check onboarding-check wiki-protocol-check code-map-check critical-integrity-check arch-check

.PHONY: critical-integrity-check
critical-integrity-check:
	cargo build -p server
	$(PYTHON) scripts/critical-integrity-e2e.py

.PHONY: code-map code-map-check
# docs/code-map.md is generated from the first header sentence of every source
# file (scripts/gen-code-map.py). code-map writes it; code-map-check refuses a
# missing or bad header, a stale map and a stale glossary. Stdlib Python only.
code-map:
	$(PYTHON) scripts/gen-code-map.py

code-map-check:
	$(PYTHON) scripts/gen-code-map.py --check

# Measured code-health numbers may fall but not rise (CONTRIBUTING.md,
# Code-health ratchet). Last in `make check`, so its "re-record" exit (3)
# never hides a failing test. Then the branch against its target: a raise
# recorded with --write still fails there without the maintainer's word.
ARCH_AGAINST ?= origin/master
arch-check:
	$(PYTHON) scripts/check-arch-ratchet.py --check
	@if git rev-parse --verify -q "$(ARCH_AGAINST)^{commit}" >/dev/null; then \
		$(PYTHON) scripts/check-arch-ratchet.py --against "$(ARCH_AGAINST)"; \
	else \
		echo "arch-check: no $(ARCH_AGAINST) in this checkout; the comparison with the target branch is skipped"; \
	fi

# The checks that need no Docker, cargo or npm, in well under a minute
# (docs/dev/brief.md): every change runs them before a push, and the pre-push
# hook runs them. The maintainers' tree adds its own checks through an
# include this file reads when it exists (MAINTAINER_CHECKS). One line
# per check; the output of a failing one follows it, and the target fails if any
# check fails. cargo fmt and clippy are not here: they need the toolchain of the
# CI image and run in `make check`. The export check reads HEAD, not the working
# tree; it classifies only where the private list exists (the public tree
# has none and is the export's output). ShellCheck runs where it is installed;
# where it is not, the line says it was skipped. QUICK_TESTS are the unit tests
# of the scripts these checks and the gate record use.
QUICK_TESTS := test_arch_ratchet test_code_map test_export_public_tree test_skill_bundles test_change_insight test_feature_map test_test_areas test_area_status test_gate_record test_check_changelog
# The maintainers' checks, where their tree has them; the public tree has none.
-include $(wildcard scripts/*/maintainer-checks.mk)
.PHONY: quick hooks
quick:
	@failed=0; \
	run() { \
		name=$$1; shift; \
		if out=$$("$$@" 2>&1); then echo "ok    $$name"; \
		else echo "FAIL  $$name"; printf '%s\n' "$$out" | tail -n 25 | sed 's/^/      /'; failed=1; fi; \
	}; \
	run "arch ratchet (--check, --against $(ARCH_AGAINST))" $(MAKE) --no-print-directory arch-check; \
	run "code map" $(MAKE) --no-print-directory code-map-check; \
	run "skill bundle file list" $(PYTHON) scripts/skill_bundle_files.py . --check; \
	run "what no published file may hold (export refusals on the tree)" $(PYTHON) scripts/export_refusals.py --check; \
	if [ -n "$(MAINTAINER_CHECKS)" ]; then $(MAKE) --no-print-directory $(MAINTAINER_CHECKS) || failed=1; \
	else echo "skip  maintainer checks (none in this tree)"; fi; \
	run "no merge conflict markers" sh -c '! git grep -nE "^(<<<<<<<|>>>>>>>) "'; \
	run "changelog keeps its releases (against $(ARCH_AGAINST))" $(PYTHON) scripts/check-changelog.py --against $(ARCH_AGAINST); \
	run "documentation links" $(PYTHON) scripts/check-doc-links.py; \
	run "brief and feature pages" $(PYTHON) scripts/check-feature-map.py; \
	run "every test in one area" $(PYTHON) scripts/test-areas.py; \
	run "panic surface" $(PYTHON) scripts/check-panic-surface.py; \
	run "browser specs close their pages" $(PYTHON) scripts/check-browser-pages.py; \
	if command -v $(SHELLCHECK) >/dev/null 2>&1; then run "shellcheck" $(SHELLCHECK) $(SHELL_SCRIPTS); \
	else echo "skip  shellcheck (not installed: the shell scripts were not checked; make check runs it)"; fi; \
	run "scripts unit tests" sh -c 'cd skill/agent-room/tests && $(PYTHON) -m unittest -q $(QUICK_TESTS)'; \
	exit $$failed

# Links the hooks directory's pre-push to scripts/hooks/pre-push. A link and
# not core.hooksPath, so any other hook a contributor keeps there still runs;
# a pre-push hook of their own is left alone. A link to any checkout's
# scripts/hooks/pre-push is ours (worktrees share one hooks directory) and is
# kept while it resolves. Skip the hook for one push with
# `git push --no-verify`; delete the link to stop it.
hooks:
	@dir=$$(git rev-parse --git-path hooks) && mkdir -p "$$dir" && target="$$dir/pre-push"; \
	ours="$$(pwd)/scripts/hooks/pre-push"; \
	case "$$(readlink "$$target" 2>/dev/null)" in \
		*/scripts/hooks/pre-push) if [ -e "$$target" ]; then echo "already installed: $$target -> $$(readlink "$$target")"; exit 0; fi ;; \
		*) if [ -e "$$target" ] || [ -L "$$target" ]; then \
			echo "make hooks: $$target is another hook; left as it is. Call scripts/hooks/pre-push from it, or move it and run make hooks again." >&2; \
			exit 1; \
		fi ;; \
	esac; \
	ln -sfn "$$ours" "$$target" && echo "installed: $$target -> $$ours (skip once: git push --no-verify)"

rust-check:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo build -p loca-media -p loca-scribe
	cargo test --workspace --no-fail-fast
	$(PYTHON) scripts/check-panic-surface.py
	./scripts/check-release.sh

python-check:
	$(PYTHON) -m unittest discover -s skill/agent-room/tests -p 'test_*.py'
	$(PYTHON) -m unittest discover -s skill/loca-care/tests -p 'test_*.py'
	$(PYTHON) -m py_compile scripts/audit-pending-replies.py scripts/conformance-runtime-v2.py scripts/conformance-late-commentary.py \
		scripts/soak-runtime-v2-shadow.py scripts/benchmark-local.py scripts/wiki-native-e2e.py scripts/wiki-runtime-e2e.py scripts/wiki-autonomy-e2e.py \
		scripts/upgrade-server.py

shell-check:
	bash -n $(SHELL_SCRIPTS)
	$(SHELLCHECK) $(SHELL_SCRIPTS)

docs-check:
	$(PYTHON) scripts/check-doc-links.py
	$(PYTHON) scripts/check-feature-map.py
	$(PYTHON) scripts/test-areas.py
	$(PYTHON) scripts/check-browser-pages.py
	git diff --check

compose-check:
	@if env -u ADMIN_TOKEN -u PUBLIC_SERVER_URL \
		docker compose -f docker-compose.yml config >/dev/null 2>&1; then \
		echo "production compose accepted missing secrets" >&2; \
		exit 1; \
	fi
	ADMIN_TOKEN=adm_ci_only \
		PUBLIC_SERVER_URL=https://loca.example.com \
		docker compose -f docker-compose.yml config >/dev/null
	docker compose -f compose.dev.yml config >/dev/null

smoke:
	./scripts/smoke.sh

onboarding-check:
	cargo build -p server
	$(PYTHON) scripts/onboarding-e2e.py

.PHONY: wiki-protocol-check
wiki-protocol-check:
	cargo build -p server
	$(PYTHON) scripts/wiki-protocol-e2e.py

.PHONY: wiki-native-check
# Explicit opt-in: ordinary make check must never spend model credits or require
# a developer's native login. A missing runtime/login is failure, not a skip/GO.
WIKI_RUNTIME ?= codex
WIKI_NATIVE_ARGS ?=
wiki-native-check:
	cargo build -p server
	$(PYTHON) scripts/wiki-native-e2e.py --runtime $(WIKI_RUNTIME) $(WIKI_NATIVE_ARGS)

.PHONY: wiki-runtime-check
# Shipped runner with a natural drafting prompt, not the component-test oracle.
# Native --binary/--node flags differ from the reader component gate's flags.
WIKI_RUNTIME_ARGS ?=
wiki-runtime-check:
	cargo build -p server
	$(PYTHON) scripts/wiki-runtime-e2e.py --runtime $(WIKI_RUNTIME) $(WIKI_RUNTIME_ARGS)

.PHONY: wiki-autonomy-check
# Native model credits/login are required. A short run is only preflight;
# --soak-seconds 10800 exercises periodic native replies and durable restart.
WIKI_AUTONOMY_ARGS ?=
wiki-autonomy-check:
	cargo build -p server
	$(PYTHON) scripts/wiki-autonomy-e2e.py --runtime $(WIKI_RUNTIME) $(WIKI_AUTONOMY_ARGS)

package-check:
	./scripts/build-remote-agent-kit.sh
	@stage=$$(mktemp -d); \
	trap 'rm -rf "$$stage"' EXIT; \
	unzip -q dist/loca-remote-agent.zip -d "$$stage"; \
	cd "$$stage/loca-remote-agent"; \
	sha256sum -c SHA256SUMS

container-check:
	docker build --tag loca:local-check .
	./scripts/image-smoke.sh loca:local-check

# SHARD=i/n runs one part of the suite (Playwright splits it by file), as CI
# does in four jobs at once.
browser-check:
	npm run test:browser -- $(if $(SHARD),--shard=$(SHARD))

DELIVERY_BINARY ?= target/debug/room-server
DELIVERY_LISTENER ?= skill/agent-room/listen.py
DELIVERY_PORT ?= 18990

delivery-check:
	$(PYTHON) scripts/delivery-harness.py --binary $(DELIVERY_BINARY) \
		--listener $(DELIVERY_LISTENER) --agents alice,bob,carol \
		--lead alice --recipient all --supervised --restart --port $(DELIVERY_PORT)
	$(PYTHON) scripts/delivery-harness.py --binary $(DELIVERY_BINARY) \
		--listener $(DELIVERY_LISTENER) --agents alice,bob,carol \
		--lead alice --recipient lead --supervised --restart --port $$(( $(DELIVERY_PORT) + 1 ))

benchmark-local:
	$(PYTHON) scripts/benchmark-local.py

runtime-v2-soak:
	@state_dir=".runtime-v2-soak/$$(date -u +%Y%m%dT%H%M%SZ)"; \
	mkdir -p "$$state_dir"; \
	./scripts/soak-runtime-v2-shadow.py \
		--duration-seconds 10800 \
		--interval-seconds 600 \
		--state-dir "$$state_dir" \
		--output "$$state_dir/result.json"
