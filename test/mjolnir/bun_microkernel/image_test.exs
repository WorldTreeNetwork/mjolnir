defmodule Mjolnir.BunMicrokernel.ImageTest do
  use ExUnit.Case, async: true

  alias Mjolnir.BunMicrokernel.{Catalog, Image}

  @mkfs System.find_executable("mkfs.ext4") ||
          Enum.find(["/usr/sbin/mkfs.ext4", "/sbin/mkfs.ext4"], &File.exists?/1)

  setup do
    root = Path.join(System.tmp_dir!(), "mj-bmk-img-#{System.unique_integer([:positive])}")
    src = Path.join(root, "src")
    File.mkdir_p!(src)
    on_exit(fn -> File.rm_rf!(root) end)

    write = fn rel, body ->
      path = Path.join(src, rel)
      File.mkdir_p!(Path.dirname(path))
      File.write!(path, body)
    end

    write.("dist/server.js", "console.log('hi')")
    write.("public/hello.txt", "hello")
    write.("public/css/site.css", "body{}")
    write.("node_modules/x/index.js", "nope")
    write.("README.md", "readme")
    {:ok, root: root, src: src, write: write}
  end

  describe "select/3" do
    test "entry first, globs recursive, sorted and deduped", %{src: src} do
      assert {:ok, ["dist/server.js", "public/css/site.css", "public/hello.txt"]} =
               Image.select(src, "dist/server.js", ["public/**", "dist/*.js"])

      assert {:ok, ["dist/server.js"]} = Image.select(src, "dist/server.js", [])
    end

    test "a glob naming a directory takes the files under it", %{src: src} do
      assert {:ok, ["dist/server.js", "public/css/site.css", "public/hello.txt"]} =
               Image.select(src, "dist/server.js", ["public"])
    end

    test "single-segment wildcards, braces and classes", %{src: src} do
      assert {:ok, ["dist/server.js", "README.md"]} =
               Image.select(src, "dist/server.js", ["*.md"])

      assert {:ok, ["dist/server.js", "public/css/site.css"]} =
               Image.select(src, "dist/server.js", ["public/*/*.{css,scss}"])

      assert {:ok, ["dist/server.js", "public/hello.txt"]} =
               Image.select(src, "dist/server.js", ["public/[gh]ello.txt"])

      assert {:ok, ["dist/server.js", "public/css/site.css", "public/hello.txt"]} =
               Image.select(src, "dist/server.js", ["**/*.{txt,css}"])
    end

    test "missing entry", %{src: src} do
      assert {:error, {:entry_missing, "dist/nope.js"}} = Image.select(src, "dist/nope.js", [])
      assert {:error, {:entry_missing, "dist"}} = Image.select(src, "dist", [])
    end

    test "absolute and .. patterns are refused", %{src: src} do
      assert {:error, {:path_not_relative, "/etc/*"}} =
               Image.select(src, "dist/server.js", ["/etc/*"])

      assert {:error, {:path_not_relative, "../**"}} =
               Image.select(src, "dist/server.js", ["../**"])

      assert {:error, {:path_not_relative, "/x.js"}} = Image.select(src, "/x.js", [])
    end

    test "symlinks inside are fine, symlinks outside are refused", %{root: root, src: src} do
      File.write!(Path.join(root, "secret"), "s")
      File.ln_s!("hello.txt", Path.join(src, "public/alias.txt"))

      assert {:ok,
              ["dist/server.js", "public/alias.txt", "public/css/site.css", "public/hello.txt"]} =
               Image.select(src, "dist/server.js", ["public/**"])

      File.ln_s!("../../secret", Path.join(src, "public/leak.txt"))

      assert {:error, {:symlink_escape, "public/leak.txt"}} =
               Image.select(src, "dist/server.js", ["public/**"])

      File.ln_s!(Path.join(root, "secret"), Path.join(src, "entry.js"))
      assert {:error, {:symlink_escape, "entry.js"}} = Image.select(src, "entry.js", [])
    end

    test "a symlinked directory pointing out is refused", %{root: root, src: src} do
      File.mkdir_p!(Path.join(root, "outside"))
      File.write!(Path.join(root, "outside/x.js"), "x")
      File.ln_s!(Path.join(root, "outside"), Path.join(src, "lib"))

      assert {:error, {:symlink_escape, "lib/x.js"}} = Image.select(src, "lib/x.js", [])
      assert {:error, {:symlink_escape, "lib"}} = Image.select(src, "dist/server.js", ["lib"])
    end
  end

  test "digest depends on pin, guest.json, paths and bytes", %{src: src} do
    files = ["dist/server.js", "public/hello.txt"]
    {:ok, d1} = Image.digest("pin-a", "{}", src, files)
    assert {:ok, ^d1} = Image.digest("pin-a", "{}", src, files)
    refute match?({:ok, ^d1}, Image.digest("pin-b", "{}", src, files))
    refute match?({:ok, ^d1}, Image.digest("pin-a", "{ }", src, files))
    refute match?({:ok, ^d1}, Image.digest("pin-a", "{}", src, ["dist/server.js"]))
  end

  describe "pack/5" do
    if @mkfs == nil, do: @describetag(skip: "mkfs.ext4 not installed")

    setup %{root: root} do
      base = Path.join(root, "btrfs/@base")
      pin_name = "bun-microkernel-1.4.5-20261208"
      tree = Path.join(base, pin_name)

      for dir <- ~w(bin etc app proc sys dev tmp), do: File.mkdir_p!(Path.join(tree, dir))
      File.write!(Path.join(tree, "init"), "#!init")
      File.write!(Path.join(tree, "bin/bun"), "bun")
      File.write!(Path.join(tree, "etc/hosts"), "127.0.0.1 localhost\n")

      File.write!(
        Path.join(base, pin_name <> ".guest.json"),
        Jason.encode!(%{
          "kind" => "bun-microkernel",
          "pin" => pin_name,
          "bun_version" => "1.4.5",
          "cmdline" => "console=ttyS0"
        })
      )

      {:ok, pin} = Catalog.resolve(pin_name, nil, Path.join(root, "btrfs"))
      {:ok, pin: pin, image_dir: Path.join(root, "images")}
    end

    test "packs a 2 MiB-aligned read-only image and reuses it", ctx do
      %{pin: pin, src: src, image_dir: dir, write: write} = ctx

      assert {:ok, img} = Image.pack(pin, src, "dist/server.js", ["public/**"], image_dir: dir)
      assert img.reused == false
      assert img.entry == "dist/server.js"
      assert img.files == ["dist/server.js", "public/css/site.css", "public/hello.txt"]
      assert img.path == Path.join(dir, img.digest <> ".ext4")
      assert rem(img.size, 2 * 1024 * 1024) == 0
      assert %File.Stat{size: size, mode: mode} = File.stat!(img.path)
      assert size == img.size
      assert Bitwise.band(mode, 0o777) == 0o444
      assert File.ls!(dir) == [img.digest <> ".ext4"]

      debugfs = System.find_executable("debugfs") || "/usr/sbin/debugfs"

      if File.exists?(debugfs) do
        {out, 0} = System.cmd(debugfs, ["-R", "cat /app/public/hello.txt", img.path])
        assert out =~ "hello"
        {ls, 0} = System.cmd(debugfs, ["-R", "ls -p /", img.path])
        assert ls =~ "/init/"
        refute ls =~ "node_modules"
      end

      assert {:ok, again} = Image.pack(pin, src, "dist/server.js", ["public/**"], image_dir: dir)
      assert again.reused == true
      assert again.digest == img.digest

      write.("public/hello.txt", "changed")

      assert {:ok, changed} =
               Image.pack(pin, src, "dist/server.js", ["public/**"], image_dir: dir)

      assert changed.reused == false
      refute changed.digest == img.digest
    end

    test "missing entry fails before packing", %{pin: pin, src: src, image_dir: dir} do
      assert {:error, {:entry_missing, "nope.js"}} =
               Image.pack(pin, src, "nope.js", [], image_dir: dir)

      refute File.exists?(dir)
    end
  end
end
