fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winres::WindowsResource::new();
        let ico = std::path::Path::new("../shared/Assets/app.ico");
        if ico.exists() {
            res.set_icon(ico.to_str().unwrap());
        }
        res.set_manifest_file("app.manifest");
        res.set("ProductName", "一件 Todo");
        res.set("FileDescription", "一件 Todo");
        let _ = res.compile();
    }
}
