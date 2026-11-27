-- AOS 覆盖项：只放与发行版体验相关的设置，其余交给 LazyVim 默认值
local opt = vim.opt

opt.relativenumber = true
opt.scrolloff = 8
opt.undofile = true
-- AOS 桌面自带 wl-clipboard；Neovim 0.10+ 会自动选择 wl-copy / wl-paste
opt.clipboard = "unnamedplus"
