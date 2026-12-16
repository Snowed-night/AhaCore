.DEFAULT_GOAL := build

.PHONY: test-vm
test-vm:
	python3 UTtests/test_vm.py
BASE ?= 1
OFFLINE ?= 1

# 评测与消融实验编译期开关，全量透传给 os/Makefile 再 export 给 cargo。
UT_TESTS ?= 0
LOG ?=
SCHED_ALGO ?=
COW_MODE ?=
MLFQ_BOOST_US ?=
TIMER_HZ ?=

EVAL_ARGS := UT_TESTS=$(UT_TESTS) LOG=$(LOG) SCHED_ALGO=$(SCHED_ALGO) \
	COW_MODE=$(COW_MODE) MLFQ_BOOST_US=$(MLFQ_BOOST_US) TIMER_HZ=$(TIMER_HZ)

# 基线入口：先构建第五章用户程序和内核，run 再启动 QEMU。
.PHONY: build run
build run:
	$(MAKE) -C os $@ BASE=$(BASE) OFFLINE=$(OFFLINE) $(EVAL_ARGS)

# ---- Lab 1 评测入口 -------------------------------------------------------
STAGE ?=
LEVEL ?=
.PHONY: test-baseline test-cow test-lab1 grade-lab1 bench-lab1
test-baseline:
	python3 UTtests/test_baseline.py
test-cow:
	python3 UTtests/test_cow.py
test-lab1:
	python3 UTtests/test_lab1.py $(if $(STAGE),--stage $(STAGE),) $(if $(LEVEL),--level $(LEVEL),)
grade-lab1:
	python3 UTtests/grade_lab1.py
bench-lab1:
	python3 UTtests/bench_lab1.py --all --plot

CONTAINER_NAME ?= rcore-container-qemu8
DOCKER_NAME ?= rcore-docker-qemu8
.PHONY: docker build_docker attach_docker rebuild_docker fmt

docker:
	if ! docker images --format "{{.Repository}}" | grep -q "^${DOCKER_NAME}$$"; then \
		echo "❌ image '${DOCKER_NAME}' not exits，start building..."; \
		make build_docker; \
	else \
		echo "✅ image '${DOCKER_NAME}' was built, skip building..."; \
	fi; \
	if docker ps -a --filter "name=^/${CONTAINER_NAME}$$" --format "{{.Names}}" | grep -q "${CONTAINER_NAME}"; then \
		echo "✅ find existing container: ${CONTAINER_NAME}，accessing..."; \
		if ! docker ps --filter "name=^/${CONTAINER_NAME}$$" --format "{{.Names}}" | grep -q "${CONTAINER_NAME}"; then \
			echo "🔧 container isn't running，start launching..."; \
			docker start ${CONTAINER_NAME}; \
		fi; \
		docker exec -it ${CONTAINER_NAME} bash; \
	else \
		echo "🚀 no existing container is found: ${CONTAINER_NAME}，start creating new container..."; \
		docker run --network host -it -d \
			--name ${CONTAINER_NAME} \
			-v ${CURDIR}:/mnt \
			-w /mnt \
			${DOCKER_NAME} \
			bash; \
		docker exec -it ${CONTAINER_NAME} bash; \
	fi

# build docker if container doesn't exist
build_docker:
	docker build -t ${DOCKER_NAME} .

attach_docker:
	@if docker ps -a --filter "name=^/${CONTAINER_NAME}$$" --format "{{.Names}}" | grep -q "${CONTAINER_NAME}"; then \
		if ! docker ps --filter "name=^/${CONTAINER_NAME}$$" --format "{{.Names}}" | grep -q "${CONTAINER_NAME}"; then \
			docker start ${CONTAINER_NAME}; \
		fi; \
		docker exec -it ${CONTAINER_NAME} bash; \
	else \
		echo "❌ no existing container is found: ${CONTAINER_NAME}，please run 'make docker' to create container"; \
	fi

rebuild_docker:
	@echo "🗑️ delete existing container ${CONTAINER_NAME}..."; \
	docker rm -f ${CONTAINER_NAME} 2>/dev/null; \
	echo "🚀 start creating container..."; \
	docker run --network host -it -d \
		--name ${CONTAINER_NAME} \
		-v ${CURDIR}:/mnt \
		-w /mnt \
		${DOCKER_NAME} \
		bash; \
	docker exec -it ${CONTAINER_NAME} bash;

fmt:
	cd os ; cargo fmt; cd ..
