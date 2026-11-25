# AgentGuard-Sync — build, test and benchmark entry points (CLAUDE.md "Commands").
# Targets whose code does not exist yet print "TODO <task-id>" and exit 0 (TASKS.md T1.1).

CARGO := cargo
RUST  := --manifest-path server/Cargo.toml
MVN   := mvn -q -f agents/pom.xml

.PHONY: build test test-integration verify stress server server-admin smoke \
        bench-quick bench plots loadgen microbench crash-test \
        pg-up pg-down bench-pg cluster-up cluster-down learning-audit clean

build:
	$(CARGO) build --release $(RUST)
	$(MVN) package -DskipTests

test:
	$(CARGO) test $(RUST)
	$(MVN) test

verify:
	$(CARGO) fmt $(RUST) --check
	$(CARGO) clippy $(RUST) --all-targets -- -D warnings
	$(CARGO) test $(RUST)
	$(MVN) verify

learning-audit:
	python3 scripts/learning_audit.py

clean:
	$(CARGO) clean $(RUST)
	$(MVN) clean

# Not built yet: each prints the task that builds it.
test-integration: ; @echo "TODO T2.1"
stress:           ; @echo "TODO T1.3"
server:           ; @echo "TODO T1.4"
server-admin:     ; @echo "TODO T1.6"
crash-test:       ; @echo "TODO T1.7"
microbench:       ; @echo "TODO T1.8"
loadgen:          ; @echo "TODO T1.9"
smoke:            ; @echo "TODO T2.6"
bench-quick:      ; @echo "TODO T3.1"
bench:            ; @echo "TODO T3.2"
plots:            ; @echo "TODO T3.3"
pg-up:            ; @echo "TODO T4.1"
pg-down:          ; @echo "TODO T4.1"
bench-pg:         ; @echo "TODO T4.1"
cluster-up:       ; @echo "TODO T4.4"
cluster-down:     ; @echo "TODO T4.4"
