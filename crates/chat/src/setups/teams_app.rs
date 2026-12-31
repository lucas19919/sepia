//! Sepia's app for Teams, zipped as Teams admin takes it, with icons drawn here.

use sepia_gateway::hosts;
use serde_json::json;

/// Sepia's app for Teams: a manifest naming the bot and Sepia's address, with its two icons, zipped as Teams takes it.
pub fn teams_app(app_id: &str, address: &str) -> Result<Vec<u8>, String> {
    if app_id.len() != 36 || !app_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err("Paste the bot's app ID first.".to_string());
    }
    let host = hosts::parse(address).filter(|a| a.https).map(|a| a.host).ok_or("Give Sepia's public https address first.")?;
    let manifest = json!({
        "$schema": "https://developer.microsoft.com/en-us/json-schemas/teams/v1.17/MicrosoftTeams.schema.json",
        "manifestVersion": "1.17", "version": "1.0.0", "id": app_id,
        "developer": { "name": "Sepia", "websiteUrl": address, "privacyUrl": address, "termsOfUseUrl": address },
        "name": { "short": "Sepia", "full": "Sepia" },
        "description": { "short": "Your decisions and questions, in Teams.", "full": "Sepia brings the work that waits on you into Teams, and answers what you ask at your own clearance." },
        "icons": { "color": "color.png", "outline": "outline.png" }, "accentColor": "#2F6F6A",
        "bots": [{ "botId": app_id, "scopes": ["personal", "team", "groupChat"], "supportsFiles": false, "isNotificationOnly": false }],
        "permissions": ["identity", "messageTeamMembers"], "validDomains": [host],
    });
    let files = [
        ("manifest.json", serde_json::to_vec_pretty(&manifest).map_err(|_| "The app couldn't be written.".to_string())?),
        ("color.png", png(192, [0x2F, 0x6F, 0x6A])),
        ("outline.png", png(32, [0xFF, 0xFF, 0xFF])),
    ];
    Ok(zip(&files))
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A square PNG of one colour, its pixels stored uncompressed.
pub(super) fn png(size: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut raw = Vec::new();
    for _ in 0..size {
        raw.push(0);
        for _ in 0..size {
            raw.extend_from_slice(&rgb);
        }
    }
    // zlib with stored deflate blocks, then its Adler-32.
    let mut z = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        z.push(u8::from(i + 1 == chunks.len()));
        let len = chunk.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = |kind: &[u8], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend_from_slice(&size.to_be_bytes());
    header.extend_from_slice(&size.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &header);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

/// A zip of files, each stored as it is.
pub(super) fn zip(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        let head = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central {
                h.extend_from_slice(&20u16.to_le_bytes());
            }
            for v in [20u16, 0, 0, 0, 0x21] {
                h.extend_from_slice(&v.to_le_bytes());
            }
            h.extend_from_slice(&crc.to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            if central {
                for v in [0u16, 0, 0] {
                    h.extend_from_slice(&v.to_le_bytes());
                }
                h.extend_from_slice(&0u32.to_le_bytes());
                h.extend_from_slice(&offset.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend_from_slice(&head(0x0403_4b50, false));
        out.extend_from_slice(data);
        central.extend_from_slice(&head(0x0201_4b50, true));
    }
    let start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    for v in [0u16, 0, files.len() as u16, files.len() as u16] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_teams_app_is_a_zip_with_its_manifest_and_icons() {
        let zipped = teams_app("00000000-0000-0000-0000-000000000001", "https://sepia.acme.example").unwrap();
        assert_eq!(&zipped[..4], b"PK\x03\x04");
        let text = String::from_utf8_lossy(&zipped);
        assert!(text.contains("manifest.json") && text.contains("color.png") && text.contains("sepia.acme.example"));
        assert!(teams_app("not-an-id", "https://sepia.acme.example").is_err());
        assert!(teams_app("00000000-0000-0000-0000-000000000001", "http://localhost:8787").is_err());
        assert_eq!(&png(4, [1, 2, 3])[1..4], b"PNG");
    }
}
