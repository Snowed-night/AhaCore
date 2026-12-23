.DEFAULT_GOAL := build
BASE ?= 1
OFFLINE ?= 1

# 基线入口：先构建第五章用户程序和内核，run 再启动 QEMU。
.PHONY: build run
build run:
	$(MAKE) -C os $@ BASE=$(BASE) OFFLINE=$(OFFLINE)

.PHONY: fmt
fmt:
	cd os && cargo fmt

include .devcontainer/docker.mk
