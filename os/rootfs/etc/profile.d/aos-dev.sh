# AOS 开发环境：podman 作为 docker 兼容入口，mise 管理语言版本
if ! command -v docker >/dev/null 2>&1 && command -v podman >/dev/null 2>&1; then
  docker() { podman "$@"; }
fi

if ! command -v docker-compose >/dev/null 2>&1 && command -v podman-compose >/dev/null 2>&1; then
  docker-compose() { podman-compose "$@"; }
fi

# 只在交互式 shell 激活 mise，脚本调用不额外改 PATH
case $- in
  *i*)
    if command -v mise >/dev/null 2>&1; then
      eval "$(mise activate bash)"
    fi
    ;;
esac
