CC ?= cc
CFLAGS ?= -std=c11 -O2 -Wall -Wextra -Werror

.PHONY: all test clean

all: aos-baseline

aos-baseline: aos_baseline.c
	$(CC) $(CFLAGS) -o $@ $<

test: all
	sh ./test-protocol.sh

clean:
	rm -f aos-baseline
