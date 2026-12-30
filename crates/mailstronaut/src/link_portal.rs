//! Opens an address of the web in the browser.

use std::time::Duration;

use tokio_util::sync::CancellationToken;

pub async fn open(address: &str, cancel: &CancellationToken) -> Result<(), &'static str> {
    open_with_timeout(address, cancel, Duration::from_secs(60)).await
}

async fn open_with_timeout(
    address: &str,
    cancel: &CancellationToken,
    timeout: Duration,
) -> Result<(), &'static str> {
    if !address.starts_with("https://") && !address.starts_with("http://") {
        return Err("This is not a web page.");
    }
    let uri = ashpd::Uri::parse(address).map_err(|_| "Invalid web link.")?;
    cancel
        .run_until_cancelled(tokio::time::timeout(timeout, async {
            let request = ashpd::desktop::open_uri::OpenFileRequest::default()
                .send_uri(&uri)
                .await
                .map_err(|_| "Browser portal is unavailable or refused the request.")?;
            request
                .response()
                .map_err(|_| "Opening the link was cancelled or refused.")
        }))
        .await
        .ok_or("Opening the link was cancelled.")?
        .map_err(|_| "Browser portal did not respond. Try again.")?
}

#[cfg(test)]
mod tests;
