#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::wildcard_imports,
    clippy::indexing_slicing
)]

use proptest::prelude::*;
use scanner::CodeSkeletonizer;

#[test]
fn rust_skeleton_handles_lifetimes_raw_strings_char_braces_and_impl_return_types() {
    let code = concat!(
        "use std::path::Path;\n\n",
        "#[derive(Debug, Clone)]\n",
        "pub struct Service<S> {\n",
        "    scanner: S,\n",
        "}\n\n",
        "impl<S> Service<S>\n",
        "where\n",
        "    S: Send,\n",
        "{\n",
        "    pub fn render<'a, 'b: 'a>(x: &'a str, c: char) -> impl Iterator<Item = &'b str> {\n",
        "        let fake = r#\"pub fn fake() { } }\"#;\n",
        "        let brace = '{';\n",
        "        std::iter::once(x)\n",
        "    }\n",
        "}\n"
    );

    let skel = CodeSkeletonizer::new().extract_to_string("crates/core/src/service.rs", code);
    assert!(skel.len() <= code.len());
    assert!(skel.contains("pub struct Service<S>"));
    assert!(skel.contains("scanner: S,"));
    assert!(skel.contains("impl<S> Service<S>"));
    assert!(
        skel.contains(
            "pub fn render<'a, 'b: 'a>(x: &'a str, c: char) -> impl Iterator<Item = &'b str> { /* ... */ }"
        )
    );
    assert!(!skel.contains("fake()"));
    assert!(!skel.contains("std::iter::once"));
}

#[test]
fn csharp_skeleton_handles_attributes_verbatim_strings_properties_and_arrow_members() {
    let code = concat!(
        "using System;\n\n",
        "namespace MyApp.Api;\n\n",
        "[ApiController]\n",
        "[Route(\"api/{id}\")]\n",
        "public class OrderController(IRepo repo) : ControllerBase\n",
        "{\n",
        "    private readonly IRepo _repo = repo;\n",
        "    public string Name { get; set; }\n",
        "    public int Count\n",
        "    {\n",
        "        get { return _repo.CountAllItems(); }\n",
        "    }\n",
        "    public int Compute(int x) => x * 2 + _repo.GetOffset(x);\n",
        "    public async Task<Order> GetAsync(int id)\n",
        "    {\n",
        "        var s = @\"public class Fake { void X() {\";\n",
        "        return await _repo.FindAsync(id);\n",
        "    }\n",
        "}\n"
    );

    let skel = CodeSkeletonizer::new().extract_to_string("src/OrderController.cs", code);
    assert!(skel.len() <= code.len());
    assert!(skel.contains("public class OrderController(IRepo repo) : ControllerBase"));
    assert!(skel.contains("private readonly IRepo _repo = repo;"));
    assert!(skel.contains("public string Name { get; set; }"));
    assert!(skel.contains("get { /* ... */ }"));
    assert!(skel.contains("public int Compute(int x) => /* ... */;"));
    assert!(skel.contains("public async Task<Order> GetAsync(int id)\n    { /* ... */ }"));
    assert!(!skel.contains("FindAsync"));
    assert!(!skel.contains("class Fake"));
}

#[test]
fn tsx_skeleton_handles_template_literals_react_components_and_preserves_type_aliases() {
    let code = concat!(
        "import React from 'react';\n\n",
        "export interface UserProps {\n",
        "    id: number;\n",
        "    onClick: (id: number) => void;\n",
        "}\n\n",
        "export type Formatter = (val: string) => string;\n\n",
        "export const UserCard = ({ id, onClick }: UserProps): JSX.Element => {\n",
        "    const msg = `User ${format({ a: 1 })} }`;\n",
        "    const re = /\\{|\\}/g;\n",
        "    return <div onClick={() => onClick(id)}>{msg}</div>;\n",
        "};\n\n",
        "export const Badge = (props: { label: string }) => (\n",
        "    <span className=\"badge\">{props.label}</span>\n",
        ");\n"
    );

    let skel = CodeSkeletonizer::new().extract_to_string("web/src/UserCard.tsx", code);
    assert!(skel.len() <= code.len());
    assert!(skel.contains("onClick: (id: number) => void;"));
    assert!(skel.contains("export type Formatter = (val: string) => string;"));
    assert!(skel.contains(
        "export const UserCard = ({ id, onClick }: UserProps): JSX.Element => { /* ... */ };"
    ));
    assert!(skel.contains("export const Badge = (props: { label: string }) => /* ... */;"));
    assert!(!skel.contains("<span"));
    assert!(!skel.contains("<div"));
}

#[test]
fn java_and_go_skeletons_preserve_types_and_collapse_methods() {
    let java = concat!(
        "package com.demo;\n\n",
        "@Service\n",
        "public class UserService {\n",
        "    private final Repo repo;\n",
        "    public UserService(Repo repo) {\n",
        "        this.repo = repo;\n",
        "    }\n",
        "    public String greet(String name) {\n",
        "        var txt = \"\"\"\n",
        "            void fake() { }\n",
        "            \"\"\";\n",
        "        return \"Hello \" + name;\n",
        "    }\n",
        "}\n"
    );
    let java_skel = CodeSkeletonizer::new().extract_to_string("UserService.java", java);
    assert!(java_skel.len() <= java.len());
    assert!(java_skel.contains("public class UserService {"));
    assert!(java_skel.contains("private final Repo repo;"));
    assert!(java_skel.contains("public UserService(Repo repo) { /* ... */ }"));
    assert!(java_skel.contains("public String greet(String name) { /* ... */ }"));
    assert!(!java_skel.contains("fake()"));

    let go = concat!(
        "package server\n\n",
        "type Config struct {\n",
        "    Port int\n",
        "}\n\n",
        "func (c *Config) ListenAddr() string {\n",
        "    raw := `func fake() { }`\n",
        "    return fmt.Sprintf(\":%d\", c.Port)\n",
        "}\n"
    );
    let go_skel = CodeSkeletonizer::new().extract_to_string("server.go", go);
    assert!(go_skel.len() <= go.len());
    assert!(go_skel.contains("type Config struct {"));
    assert!(go_skel.contains("Port int"));
    assert!(go_skel.contains("func (c *Config) ListenAddr() string { /* ... */ }"));
    assert!(!go_skel.contains("Sprintf"));
}

#[test]
fn python_skeleton_handles_multiline_defs_and_ignores_fake_defs_in_docstrings() {
    let py = concat!(
        "from typing import List\n\n",
        "class Order:\n",
        "    \"\"\"\n",
        "    def fake_in_docstring():\n",
        "        return 1\n",
        "    \"\"\"\n",
        "    total: int\n\n",
        "    def calc(\n",
        "        self,\n",
        "        items: List[int],\n",
        "    ) -> int:\n",
        "        \"\"\"Doc inside body\"\"\"\n",
        "        acc = 0\n",
        "        for x in items:\n",
        "            acc += x\n",
        "        return acc\n"
    );

    let skel = CodeSkeletonizer::new().extract_to_string("app/order.py", py);
    assert!(skel.len() <= py.len());
    assert!(skel.contains("class Order:"));
    assert!(skel.contains("total: int"));
    assert!(skel.contains("def calc(\n        self,\n        items: List[int],\n    ) -> int:"));
    assert!(skel.contains("        ...\n"));
    assert!(!skel.contains("acc += x"));
}

#[test]
fn adversarial_broken_inputs_never_panic_or_exceed_input_length() {
    let skeletonizer = CodeSkeletonizer::new();
    let cases = [
        ("broken.rs", "/* unclosed comment forever fn a() { }"),
        ("nested.rs", &"{".repeat(5_000)),
        ("unclosed_str.cs", "public class A { public void M() { var s = \"unclosed; } }"),
        ("deep_tpl.ts", &"`${".repeat(1_000)),
        ("emoji.rs", "pub fn 🚀() -> &'static str { let x = \"🎉{}\"; x }"),
        ("tiny.rs", "fn a(){}"),
        ("tiny_body.rs", "fn a(){1}"),
    ];

    for (path, body) in cases {
        let out = skeletonizer.extract_to_string(path, body);
        assert!(
            out.len() <= body.len(),
            "Skeleton for `{path}` exceeded input len: {} > {}",
            out.len(),
            body.len()
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    #[test]
    fn prop_skeletonizer_never_panics_and_never_grows_beyond_input_bytes(
        ext in prop_oneof![
            Just("rs"),
            Just("cs"),
            Just("ts"),
            Just("tsx"),
            Just("java"),
            Just("go"),
            Just("py"),
            Just("toml"),
        ],
        raw in "[a-zA-Z0-9_ \t\r\n{}()\\[\\]<>\"'`/\\*#:;.,=@$!+-]{0,240}"
    ) {
        let path = format!("src/fuzz.{ext}");
        let out = CodeSkeletonizer::new().extract_to_string(&path, &raw);
        prop_assert!(out.len() <= raw.len());
    }
}
