return {
  -- 与 AOS 深色桌面一致的配色
  {
    "folke/tokyonight.nvim",
    opts = { style = "night" },
  },
  -- 默认显示点文件，方便在 AOS 里直接编辑配置
  {
    "nvim-neo-tree/neo-tree.nvim",
    opts = {
      filesystem = {
        filtered_items = { visible = true, hide_dotfiles = false },
      },
    },
  },
}
