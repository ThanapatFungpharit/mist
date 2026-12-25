# Mist: `make install` puts the `mist` compiler and language server in Cargo's
# folder of programs, usually ~/.cargo/bin; `make uninstall` removes it.
#
# ROOT=/some/folder installs to /some/folder/bin instead; give uninstall the same.

CARGO ?= cargo
ROOT ?=
root = $(if $(ROOT),--root "$(ROOT)")

.PHONY: help install uninstall

help:
	@echo 'make install     compile mist and install it'
	@echo 'make uninstall   remove it'
	@echo 'ROOT=folder      install to folder/bin, not where Cargo does'

install:
	$(CARGO) install --locked --path crates/mist-cli $(root)

uninstall:
	$(CARGO) uninstall $(root) mist-cli
