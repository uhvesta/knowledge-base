"""Reads the version, edition and Rust version from the workspace Cargo.toml."""

load("@rules_rust//rust/private:repositories.bzl", "rust_register_toolchains")
load("@toml.bzl", "toml")

_HOSTS = {
    ("linux", "amd64"): "x86_64-unknown-linux-gnu",
    ("linux", "x86_64"): "x86_64-unknown-linux-gnu",
    ("linux", "aarch64"): "aarch64-unknown-linux-gnu",
    ("linux", "arm64"): "aarch64-unknown-linux-gnu",
    ("mac os x", "aarch64"): "aarch64-apple-darwin",
    ("mac os x", "x86_64"): "x86_64-apple-darwin",
}

_TARGETS = {
    "aarch64-apple-darwin": ["@platforms//os:macos", "@platforms//cpu:aarch64"],
    "x86_64-apple-darwin": ["@platforms//os:macos", "@platforms//cpu:x86_64"],
}

def _cargo_meta_impl(rctx):
    rctx.file("BUILD.bazel", "")
    rctx.file("defs.bzl", "VERSION = {}\nEDITION = {}\n".format(
        repr(rctx.attr.version),
        repr(rctx.attr.edition),
    ))

_cargo_meta = repository_rule(
    implementation = _cargo_meta_impl,
    attrs = {
        "edition": attr.string(mandatory = True),
        "version": attr.string(mandatory = True),
    },
)

def _cargo_impl(mctx):
    package = toml.decode(mctx.read(Label("//:Cargo.toml")))["workspace"]["package"]
    host = _HOSTS[(mctx.os.name.lower(), mctx.os.arch.lower())]
    rust_register_toolchains(
        hub_name = "rust_toolchains",
        edition = package["edition"],
        versions = [package["rust-version"]],
        toolchain_triples = {host: "rust_host"},
        extra_target_triples = _TARGETS,
        rustfmt_toolchain_triples = {host: "rust_host"},
    )
    _cargo_meta(name = "cargo_meta", version = package["version"], edition = package["edition"])
    return mctx.extension_metadata(reproducible = True)

cargo = module_extension(
    implementation = _cargo_impl,
    os_dependent = True,
    arch_dependent = True,
)
