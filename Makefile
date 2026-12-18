# The @koblibs/ui package. Rust crates are standalone: run cargo inside each crate directory.
.PHONY: ui deps fmt lint check test

ui: fmt lint check test

deps:
	npm install

fmt:
	npm run format

lint:
	npm run lint

check:
	npm run check

test:
	npm test
