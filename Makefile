# Build Fathom from source. The interpreter is C11; the browser is Rust and
# currently targets macOS (AppKit/CoreGraphics/CoreText).
CC ?= cc
RUSTC ?= rustc
UNAME_S := $(shell uname -s)

CFLAGS ?= -std=c11 -O2 -Wall -Wextra -Werror -pedantic
RUSTC_FLAGS ?= --edition 2021 -O -D warnings

BROWSER_SRC := $(wildcard 浏览器/源代码/*.rs) $(wildcard 浏览器/源代码/tui/*.rs)
BROWSER_ASSETS := $(wildcard 浏览器/界面文档/*.fthui) $(wildcard 示例/*.fth)

ifeq ($(UNAME_S),Darwin)
all: interpreter browser
else
all: interpreter
endif

interpreter: 解释器/可执行/fathomc
browser: 浏览器/可执行/fathom

解释器/可执行/fathomc: 解释器/C语言版/fathom.c
	$(CC) $(CFLAGS) -o $@ $<

ifeq ($(UNAME_S),Darwin)
浏览器/可执行/fathom: $(BROWSER_SRC) $(BROWSER_ASSETS)
	$(RUSTC) $(RUSTC_FLAGS) 浏览器/源代码/main.rs -o $@
else
浏览器/可执行/fathom:
	@echo "浏览器目前只支持 macOS（需要 AppKit/CoreGraphics/CoreText）。" >&2
	@exit 1
endif

test: all
	./解释器/可执行/fathomc --self-test
	./解释器/可执行/fathomc run 示例/keluarga.fth >/dev/null
	printf 'graf g { a -> b }\n' | ./解释器/可执行/fathomc --graphs | grep -q '"name":"g"'
ifeq ($(UNAME_S),Darwin)
	./浏览器/可执行/fathom ui --dump >/dev/null
	./浏览器/可执行/fathom render --out /tmp/fathom-smoke.ppm --keys 'jalankan\n' >/dev/null
endif
	@echo "quick checks passed"

clean:
	rm -f 解释器/可执行/fathomc 浏览器/可执行/fathom /tmp/fathom-smoke.ppm

.PHONY: all interpreter browser test clean
