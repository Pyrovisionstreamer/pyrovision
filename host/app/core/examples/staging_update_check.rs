//! What a staging Host would do with the staging origins, up to the installer's download: the
//! product client ([`Production`]) checks both origins, then the offered MSI is downloaded and
//! compared with the signed manifest. It installs nothing. `tools/dev/staging-app/build.sh`
//! builds it with the staging pins.

use pyrovision_host_core::release_update::{build_info, download, offered_msi, plan, Production};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), String> {
    let build = build_info().ok_or("this build has no release number")?;
    println!(
        "installed  {} ({})",
        build.version_code,
        build.channel.as_str()
    );
    let mut client = Production::client_with(None)?;
    let report = client.check().await;
    println!("check      {report:?}");
    for line in client.health() {
        println!("health     {line:?}");
    }
    let (code, version) = offered_msi(&client).ok_or("no installer is offered")?;
    println!("offered    {version} ({code})");
    let entry = plan(&client, code).map_err(|e| format!("{e:?}"))?;
    let bytes = download(client.fetcher(), &entry)
        .await
        .map_err(|e| e.to_string())?;
    println!(
        "downloaded {} ({} bytes), as signed",
        entry.name,
        bytes.len()
    );
    if let Some(path) = std::env::args().nth(1) {
        std::fs::write(&path, &bytes).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(())
}
