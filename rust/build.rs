fn main() {
    let icon = "assets/Allcords.ico";
    println!("cargo:rerun-if-changed={icon}");
    winresource::WindowsResource::new()
        .set_icon(icon)
        .set("ProductName", "Allcords")
        .set("FileDescription", "Allcords")
        .compile()
        .expect("compile the Allcords Windows resources");
}
