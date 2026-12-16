//! `pact-sign keygen`: Ed25519 key generation with an optional deterministic seed.

use ed25519_dalek::SigningKey;

use crate::parse_hex32;

/// Run `keygen`. Invalid input exits with code 1 and a message that never contains secret material.
pub fn run(args: &[String]) {
    if let Err(message) = generate(args) {
        eprintln!("pact-sign: {message}");
        std::process::exit(1);
    }
}

fn generate(args: &[String]) -> Result<(), String> {
    let mut seed: Option<[u8; 32]> = None;
    let mut format = "json";
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--seed" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "--seed requires a 32-byte hex value".to_string())?;
                seed = Some(parse_seed(value)?);
            }
            "--format" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "--format requires `json` or `env`".to_string())?;
                format = parse_format(value)?;
            }
            "--help" | "-h" => {
                println!("usage: pact-sign keygen [--seed <32-byte-hex>] [--format json|env]");
                return Ok(());
            }
            _ if arg.starts_with("--seed=") => {
                seed = Some(parse_seed(&arg["--seed=".len()..])?);
            }
            _ if arg.starts_with("--format=") => {
                format = parse_format(&arg["--format=".len()..])?;
            }
            other => return Err(format!("unknown argument `{other}` for keygen")),
        }
        i += 1;
    }

    let seed = match seed {
        Some(seed) => seed,
        None => {
            let mut seed = [0u8; 32];
            getrandom::fill(&mut seed).map_err(|e| format!("OS random source failed: {e}"))?;
            seed
        }
    };

    let signing = SigningKey::from_bytes(&seed);
    let public = signing.verifying_key().to_bytes();
    let secret_hex = hex::encode(seed);
    let public_hex = hex::encode(public);

    match format {
        "json" => {
            println!("{{\"public_hex\":\"{public_hex}\",\"secret_hex\":\"{secret_hex}\"}}");
        }
        "env" => {
            let secret_strkey =
                stellar_strkey::Unredacted(&stellar_strkey::ed25519::PrivateKey(seed)).to_string();
            let public_strkey = stellar_strkey::ed25519::PublicKey(public).to_string();
            println!("PACT_SIGN_SECRET_HEX={secret_hex}");
            println!("PACT_SIGN_PUBLIC_HEX={public_hex}");
            println!("PACT_SIGN_SECRET={secret_strkey}");
            println!("PACT_SIGN_PUBLIC={public_strkey}");
        }
        _ => unreachable!("format parsed above"),
    }
    Ok(())
}

fn parse_seed(value: &str) -> Result<[u8; 32], String> {
    parse_hex32(value).map_err(|e| format!("invalid --seed: {e}"))
}

fn parse_format(value: &str) -> Result<&'static str, String> {
    match value {
        "json" => Ok("json"),
        "env" => Ok("env"),
        other => Err(format!(
            "unknown format `{other}`: expected `json` or `env`"
        )),
    }
}
