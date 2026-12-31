//! 发布签名工具：读取 minisign 私钥（base64 文本或文件路径），对安装包签名并写出兼容自更新校验的 .sig 文件。
use base64::{engine::general_purpose::STANDARD, Engine as _};
use minisign::{sign, SecretKeyBox};
use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 { return Err("用法：window-anchor-sign <安装包路径> [版本号]".into()); }
    let file = &args[1];
    let version = args.get(2).cloned().unwrap_or_default();
    let raw_key = std::env::var("WINDOWANCHOR_SIGNING_PRIVATE_KEY")
        .or_else(|_| std::env::var("WINDOWANCHOR_UPDATER_KEY"))
        .map_err(|_| "缺少 WINDOWANCHOR_SIGNING_PRIVATE_KEY 环境变量（私钥文本或文件路径）")?;
    let decode_private = |value: &str| -> Result<String, Box<dyn Error>> {
        let trimmed = value.trim();
        if trimmed.starts_with("untrusted comment:") { return Ok(trimmed.to_string()); }
        let decoded = STANDARD.decode(trimmed).map_err(|e| format!("私钥不是有效的 minisign 文本或 base64：{e}"))?;
        String::from_utf8(decoded).map_err(|_| "私钥 base64 解码后不是 UTF-8 文本".to_string().into())
    };
    let key_text = if Path::new(raw_key.trim()).is_file() {
        decode_private(&fs::read_to_string(raw_key.trim())?)?
    } else {
        decode_private(&raw_key)?
    };
    let password = std::env::var("WINDOWANCHOR_SIGNING_KEY_PASSWORD").ok().filter(|s| !s.is_empty());
    let key_box = SecretKeyBox::from_string(&key_text)?;
    let secret_key = key_box.into_secret_key(password)?;
    let file_name = Path::new(file).file_name().and_then(|s| s.to_str()).unwrap_or("setup.exe");
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let trusted_comment = format!("timestamp:{stamp}\tfile:{file_name}\tversion:{version}");
    let data = fs::read(file)?;
    let sig = sign(None, &secret_key, &data[..], Some(&trusted_comment), None)?;
    let encoded = STANDARD.encode(sig.to_string());
    let sig_path = format!("{file}.sig");
    fs::write(&sig_path, encoded)?;
    println!("{sig_path}");
    Ok(())
}
