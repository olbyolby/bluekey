use clap::Args;

use super::{
    bluekey::{ConnectionBusArgument, KeyboardProxy},
    device::RemoteDeviceArgs,
    Error,
};

#[derive(Args)]
pub struct Send {
    #[clap(flatten)]
    bus: ConnectionBusArgument,

    #[clap(flatten)]
    remote_device: RemoteDeviceArgs,

    /// Delay between key events in milliseconds (0–1000; zero uses 1 ms)
    #[arg(long, default_value_t = 10)]
    delay: u32,

    /// Append an Enter key after the text
    #[arg(long)]
    enter: bool,

    /// Text to send as keyboard input
    text: String,
}

fn text_with_enter(text: &str, enter: bool) -> String {
    if enter {
        format!("{text}\n")
    } else {
        text.to_owned()
    }
}

impl Send {
    pub async fn execute(&self) -> Result<(), Error<'_>> {
        let connection = self.bus.connect().await?;
        let address = self.remote_device.parse_mac().await?;

        let keyboard = KeyboardProxy::new(&connection).await?;

        let text = text_with_enter(&self.text, self.enter);
        keyboard.send_text(&address.to_string(), &text, self.delay).await?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::text_with_enter;

    #[test]
    fn enter_flag_appends_exactly_one_newline() {
        assert_eq!(text_with_enter("hello", true), "hello\n");
        assert_eq!(text_with_enter("hello\n", true), "hello\n\n");
        assert_eq!(text_with_enter("hello", false), "hello");
    }
}
