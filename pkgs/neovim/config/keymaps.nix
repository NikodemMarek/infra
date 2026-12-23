{
  globals.mapleader = " ";

  keymaps = [
    {
      mode = "n";
      key = "<leader>fn";
      action = "<cmd>noa w<cr>";
      options.desc = "Write without autocommands";
    }
    {
      mode = "n";
      key = "<leader>fg";
      action = "<cmd>noa wa<cr>";
      options.desc = "Write all without autocommands";
    }

    {
      mode = "n";
      key = "<c-h>";
      action = "<c-w><c-h>";
      options.desc = "Navigate windows to the left";
    }
    {
      mode = "n";
      key = "<c-j>";
      action = "<c-w><c-j>";
      options.desc = "Navigate windows down";
    }
    {
      mode = "n";
      key = "<c-k>";
      action = "<c-w><c-k>";
      options.desc = "Navigate windows up";
    }
    {
      mode = "n";
      key = "<c-l>";
      action = "<c-w><c-l>";
      options.desc = "Navigate windows to the right";
    }

    {
      mode = "n";
      key = "<s-left>";
      action = "<c-w><s-h>";
      options.desc = "Move window to the left";
    }
    {
      mode = "n";
      key = "<s-down>";
      action = "<c-w><s-j>";
      options.desc = "Move window down";
    }
    {
      mode = "n";
      key = "<s-up>";
      action = "<c-w><s-k>";
      options.desc = "Move window up";
    }
    {
      mode = "n";
      key = "<s-right>";
      action = "<c-w><s-l>";
      options.desc = "Move window to the right";
    }

    {
      mode = "n";
      key = "<c-up>";
      action = "<cmd>resize +2<cr>";
    }
    {
      mode = "n";
      key = "<c-down>";
      action = "<cmd>resize -2<cr>";
    }
    {
      mode = "n";
      key = "<c-right>";
      action = "<cmd>vertical resize +2<cr>";
    }
    {
      mode = "n";
      key = "<c-left>";
      action = "<cmd>vertical resize -2<cr>";
    }

    {
      mode = "v";
      key = "<";
      action = "<gv";
      options.desc = "Indent right";
    }
    {
      mode = "v";
      key = ">";
      action = ">gv";
      options.desc = "Indent left";
    }

    {
      mode = "n";
      key = "<leader>ur";
      action = "<cmd>nohl<cr>";
      options.desc = "Clear highlights";
    }
  ];
}
