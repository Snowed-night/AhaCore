# 从仓库根目录调用，挂载当前工程供容器内编译和调试。
CONTAINER_NAME ?= rcore-container-qemu8
DOCKER_NAME ?= rcore-docker-qemu8
.PHONY: docker build_docker attach_docker rebuild_docker

docker:
	if ! docker images --format "{{.Repository}}" | grep -q "^${DOCKER_NAME}$$"; then \
		echo "❌ image '${DOCKER_NAME}' not found，start building..."; \
		make build_docker || exit 1; \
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
	docker build -t ${DOCKER_NAME} .devcontainer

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
