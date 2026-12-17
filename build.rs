fn main() -> std::io::Result<()> {
    const ICON: &str = "docs/assets/mergesync.ico";
    println!("cargo:rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }

    for (binary, description) in [
        ("mergesync", "MergeSync"),
        ("mergesync-approval", "MergeSync approval helper"),
        #[cfg(feature = "mcp")]
        ("mergesync-mcp", "MergeSync MCP server"),
        #[cfg(feature = "short-alias")]
        ("ms", "MergeSync CLI alias"),
    ] {
        winresource::WindowsResource::new()
            .set_icon(ICON)
            .set("ProductName", "MergeSync")
            .set("FileDescription", description)
            .compile_for(binary)?;
    }
    Ok(())
}
