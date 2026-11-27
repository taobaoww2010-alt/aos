-- AOS 默认 Neovim 配置：LazyVim
--
-- 首次启动会克隆 lazy.nvim 并安装插件，需要网络；之后可离线使用已安装插件。
-- 用户自己的 ~/.config/nvim 优先，aos-dev 只会在缺失时复制这份配置。

vim.g.mapleader = " "
vim.g.maplocalleader = "\\"

require("config.options")
require("config.lazy")
