use std::{
    collections::{
        HashMap, 
        hash_map::Entry
    }, fmt::Pointer, ops::Deref, path::Path, str::FromStr, sync::Arc,
};

use never_say_never::Never;
use bluer::{Adapter, AdapterEvent, Address};
use evdev::KeyCode;
use futures::{Stream, StreamExt, pin_mut};
use log::{info, warn};
use serde::{Deserialize, Serialize};
use tokio::{select, sync::{Mutex, mpsc}};
use zbus::{
    Connection, 
    fdo::NameOwnerChanged, 
    interface, 
    message::Header, 
    names::OwnedUniqueName, 
    object_server::SignalEmitter
};

use blueshare::{
    bluetooth::{
        Target, 
        keyboard::Keyboard, 
        mouse::Mouse
    },
    evdev_bridge::{
        SharedShortcut, 
        Shortcut,
        EvdevBridgeError,
        KeyboardBridge,
        MouseBridge
    },
    text
};



mod devices;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize, zvariant::Type)]
#[serde(transparent)]
struct Id(u64);
impl std::fmt::Display for Id {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "<{}>", self.0)?;
        Ok(())
    }
}

struct IdSource {
    id: u64
}
impl IdSource {
    fn new() -> Self {
        Self { id: 0 }
    }
    fn next(&mut self) -> Id {
        let id = self.id;
        self.id += 1;
        Id(id)
    }
}



enum Bridge {
    Keyboard(KeyboardBridge, Address),
    Mouse(MouseBridge, Address)
}
impl Bridge {
    async fn cancel(self) -> Result<(), EvdevBridgeError> {
        match self {
            Self::Keyboard(keyboard, _) => keyboard.cancel().await.map(|_| ()),
            Self::Mouse(mouse, _) => mouse.cancel().await
        }
    }
    fn target(&self) -> Address {
        match self {
            Self::Keyboard(_, address) => *address,
            Self::Mouse(_, address) => *address
        }
    }
}

#[derive(PartialEq, Eq)]
enum Bus {
    System,
    User
}

#[derive(Debug)]
#[allow(dead_code)]
enum CleanerError {
    EmitterError(zbus::Error),
    DbusError(zbus::Error),
    BluetoothError(bluer::Error),
    StreamError
}
impl From<bluer::Error> for CleanerError {
    fn from(value: bluer::Error) -> Self {
        Self::BluetoothError(value)
    }
}
impl From<zbus::Error> for CleanerError {
    fn from(value: zbus::Error) -> Self {
        Self::DbusError(value)
    }
}

#[derive(Debug)]
enum BluekeyError {
    Cleaner(CleanerError),
    DeviceTracker(devices::DeviceTrackerError)
}
impl From<CleanerError> for BluekeyError {
    fn from(value: CleanerError) -> Self {
        Self::Cleaner(value)
    }
}
impl From<devices::DeviceTrackerError> for BluekeyError {
    fn from(value: devices::DeviceTrackerError) -> Self {
        Self::DeviceTracker(value)
    }
}
impl std::fmt::Display for BluekeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cleaner(c) => c.fmt(f),
            Self::DeviceTracker(d) => d.fmt(f)
        }
    }
}

fn unwrap<T>(result: Result<Never, T>) -> T {
    match result {
        Err(e) => e
    }
}

type Bridges = Mutex<HashMap<Id, (OwnedUniqueName, Bridge)>>;
struct Bluekey {
    bridge_id_source: IdSource,
    bridges: Arc<Bridges>,
    bridge_broken_sender: mpsc::Sender<Id>,
    
    escape_shortcut: SharedShortcut,

    keyboard_server: Arc<Keyboard>,
    mouse_server: Arc<Mouse>
}
impl Bluekey {
    async fn disconnection_bridge_cleaner(source: impl Stream<Item=NameOwnerChanged>, bridges: Arc<Bridges>, connection: Connection) -> Result<Never, CleanerError> {
        let emitter = SignalEmitter::new(&connection, "/us/colbystuff/Bluekey").map_err(|e| CleanerError::EmitterError(e))?;
        pin_mut!(source);

        loop {
            let change = source.next().await.ok_or(CleanerError::StreamError)?;

            let (old_name, new_name) = match change.args() {
                Ok(args) => (args.old_owner, args.new_owner),
                Err(_) => continue
            };
            let old_name = match old_name.deref() {
                Some(old_name) => old_name,
                None => continue
            };

            if *new_name.deref() == None {
                let mut bridges = bridges.lock().await;
                
                for (handle, (_, bridge)) in bridges.extract_if(|_, (name, _)| name == old_name) {
                    if let Err(error) = bridge.cancel().await {
                        warn!("Bridge with handle {} failed with error: {:?}", handle, error)
                    }
                    
                    emitter.bridge_broken(handle).await?;
                    info!("Cleaned handle {} from dead process", handle);
                }
                
            }
        }
    }
    async fn death_bridge_cleaner(mut source: mpsc::Receiver<Id>, bridges: Arc<Bridges>, connection: Connection) -> Result<Never, CleanerError> {
        let emitter = SignalEmitter::new(&connection, "/us/colbystuff/Bluekey").map_err(|e| CleanerError::EmitterError(e))?;

        loop {
            let bridge = source.recv().await.ok_or(CleanerError::StreamError)?;
            let mut bridges = bridges.lock().await;

            let entry = match bridges.entry(bridge) {
                Entry::Vacant(_) => continue,
                Entry::Occupied(entry) => entry
            };

            if let Err(error) = entry.remove().1.cancel().await {
                warn!("Bridge with handle {} failed with error: {:?}", bridge, error);
            }
            
            emitter.bridge_broken(bridge).await?;
            info!("Cleaned handle {} from escape or error", bridge);
        }
    }
    async fn device_disconnection_bridge_cleaner(source: impl Stream<Item=AdapterEvent>, bridges: Arc<Bridges>, connection: Connection) -> Result<Never, CleanerError> {
        pin_mut!(source);

        let emitter = SignalEmitter::new(&connection, "/us/colbystuff/Bluekey").map_err(|e| CleanerError::EmitterError(e))?;
        while let Some(event) = source.next().await {
            if let AdapterEvent::DeviceRemoved(address) = event {
                let mut bridges = bridges.lock().await;
                for (handle, (_, bridge)) in bridges.extract_if(|_, (_, bridge)| bridge.target() == address) {
                    if let Err(error) = bridge.cancel().await {
                        warn!("Bridge with handle {} failed with error: {:?}", handle, error);
                    }

                    emitter.bridge_broken(handle).await?;
                }                
            }
        };
        
        Err(CleanerError::StreamError)
    }

    async fn run(adapter: Arc<Adapter>, keyboard: Arc<Keyboard>, mouse: Arc<Mouse>, bus: Bus) -> Result<BluekeyError, zbus::Error> {
        let bridges = Arc::new(Mutex::new(HashMap::new()));
        let (sender, reciever) = mpsc::channel(16);
        
        let connection = {
            let escape_shortcut = SharedShortcut::new(Arc::new(Vec::from([KeyCode(125), KeyCode(1)])));
            let bridges = Self {
                bridge_id_source: IdSource::new(),
                bridges: bridges.clone(),
                bridge_broken_sender: sender,

                escape_shortcut: escape_shortcut.clone(),

                keyboard_server: keyboard.clone(),
                mouse_server: mouse.clone(),
            };

            let config = Config {
                keyboard_escape_shortcut: escape_shortcut
            };
            let keyboard_interface = KeyboardInterface {
                keyboard: keyboard.clone(),
                send_text_lock: Mutex::new(()),
            };

            let bus = match bus {
                Bus::System => zbus::connection::Builder::system(),
                Bus::User   => zbus::connection::Builder::session()
            };
            println!("????? {:?}", bus);
            bus?
                .name("us.colbystuff.Bluekey")?
                .serve_at("/us/colbystuff/Bluekey", bridges)?
                .serve_at("/us/colbystuff/Bluekey", config)?
                .serve_at("/us/colbystuff/Bluekey", keyboard_interface)?
                .build()
                .await?
        };
        
        let dbus = zbus::fdo::DBusProxy::new(&connection).await?;
        let source = dbus.receive_name_owner_changed().await?;

        
        Ok(select! {
            error = Self::disconnection_bridge_cleaner(source, bridges.clone(), connection.clone()) => unwrap(error).into(),
            error = Self::death_bridge_cleaner(reciever, bridges.clone(), connection.clone()) => unwrap(error).into(),
            error = Self::device_disconnection_bridge_cleaner(adapter.clone().events().await.unwrap(), bridges.clone(), connection.clone()) => unwrap(error).into(),
            error = devices::devices_tracker(connection.clone(), adapter.clone(), keyboard.clone(), mouse.clone()) => unwrap(error).into(),
        })
        


    }
}

#[interface(name = "us.colbystuff.Bluekey.Bridge1")]
impl Bluekey {
    /// Createa a new bridge from a mouse device to a bluetooth client 
    async fn bridge_mouse(&mut self, #[zbus(header)] header: Header<'_>, mouse: &Path, mac: &str) -> Result<Id, zbus::fdo::Error> {
        let name = header.sender().ok_or_else(|| zbus::fdo::Error::Failed("No unique sender name".into()))?.clone();
        let mac = Address::from_str(mac).map_err(|_| zbus::fdo::Error::InvalidArgs("Invalid MAC address".into()))?;

        // Open and grab the device
        let mut device = evdev::Device::open(mouse).map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        device.grab().map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;

        // Start the bridge
        let bridge = MouseBridge::start(
            self.mouse_server.clone(), 
            device.into_event_stream().map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?, 
            Target::Target(mac)
        );
        
        // Acquire ID and store bridge
        let id = self.bridge_id_source.next();
        self.bridges.lock().await.insert(id, (name.into(), Bridge::Mouse(bridge, mac)));
        
        
        info!("Started mouse bridge from {} to {} with handle {}", mouse.display(), mac, id);
        Ok(id)
    }
    /// Create a new keyboard from a keybaord device to a bluetooth client
    async fn bridge_keyboard(&mut self, #[zbus(header)] header: Header<'_>, keyboard: &Path, mac: &str) -> Result<Id, zbus::fdo::Error> {
        let name = header.sender().ok_or_else(|| zbus::fdo::Error::Failed("No unique sender name".into()))?.clone();
        let mac = Address::from_str(mac).map_err(|_| zbus::fdo::Error::InvalidArgs("Invalid MAC address".into()))?;

        // Open and grab the device
        let mut device = evdev::Device::open(keyboard).map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        device.grab().map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;

        // Acquire ID and start the bridge
        let id = self.bridge_id_source.next();
        let target = self.bridge_broken_sender.clone();

        let bridge = KeyboardBridge::start(
            self.keyboard_server.clone(), 
            device.into_event_stream().map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?, 
            Target::Target(mac),
            Shortcut::new(&self.escape_shortcut),
            async move || {target.send(id).await.unwrap()}
        );        
        
        // Store the bridge
        self.bridges.lock().await.insert(id, (name.into(), Bridge::Keyboard(bridge, mac)));

        info!("Started keyboard bridge from {} to {} with handle {}", keyboard.display(), mac, id);
        Ok(id)
    }

    /// Destroy a device-bluetooth bridge and stop forwarding events. A client can only break a brige they created.
    async fn destroy_bridge(&mut self, #[zbus(header)] header: Header<'_>, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>, handle: Id) -> Result<(), zbus::fdo::Error> {
        let name = header.sender().ok_or_else(|| zbus::fdo::Error::Failed("No unique sender name".into()))?.clone();

        let mut bridges = self.bridges.lock().await;
        let entry = match bridges.entry(handle) {
            Entry::Vacant(_) => Err(zbus::fdo::Error::Failed("No such handle".into())),
            Entry::Occupied(entry) => Ok(entry)
        }?;

        if name != entry.get().0 {
            return Err(zbus::fdo::Error::AccessDenied("Invalid handle".into()))
        }

        if let Err(error) = entry.remove().1.cancel().await {
            warn!("Bridge with handle {} failed with error: {:?}", handle, error);
        }
            
        emitter.bridge_broken(handle).await.unwrap();
        info!("Destroyed bridge with handle {}", handle);

        Ok(())
    }


    /// Signifies that a device with a given handle was destroyed
    #[zbus(signal)]
    async fn bridge_broken(emitter: &SignalEmitter<'_>, bridge: Id) -> Result<(), zbus::Error>;

}

struct Config {
    keyboard_escape_shortcut: SharedShortcut
}
#[interface(name = "us.colbystuff.Bluekey.Configuration1")]
impl Config {
    /// Keyboard shortcut to break out of keyboard forwarding, as a list of event dev key IDs
    #[zbus(property)]
    fn keyboard_escape_shortcut(&self) -> Vec<u16> {
        self.keyboard_escape_shortcut.keys().iter().map(|code| code.0).collect()
    }

    #[zbus(property)]
    fn set_keyboard_escape_shortcut(&self, value: Vec<u16>) {
        let value = value.into_iter().map(|value| KeyCode::new(value)).collect();
        self.keyboard_escape_shortcut.update(Arc::new(value));
    }
}

struct KeyboardInterface {
    keyboard: Arc<Keyboard>,
    send_text_lock: Mutex<()>,
}

fn text_error_to_dbus(error: text::TextError) -> zbus::fdo::Error {
    match error {
        invalid @ text::TextError::UnsupportedCharacter { .. }
        | invalid @ text::TextError::DelayTooLong { .. } => {
            zbus::fdo::Error::InvalidArgs(invalid.to_string())
        }
        delivery @ text::TextError::DeliveryFailed(_) => {
            zbus::fdo::Error::Failed(delivery.to_string())
        }
    }
}

#[interface(name = "us.colbystuff.Bluekey.Keyboard1")]
impl KeyboardInterface {
    /// Type a string on a connected Bluetooth device using the emulated keyboard.
    /// Success means local GATT writers accepted the reports, not that the remote application processed them.
    async fn send_text(&self, mac: &str, content: &str, delay_ms: u32) -> Result<(), zbus::fdo::Error> {
        let address = Address::from_str(mac).map_err(|_| zbus::fdo::Error::InvalidArgs("Invalid MAC address".into()))?;
        text::delay_from_ms(delay_ms).map_err(text_error_to_dbus)?;
        text::validate_text(content).map_err(text_error_to_dbus)?;

        let _send_guard = self.send_text_lock.lock().await;
        let devices = self.keyboard.devices().map_err(|_| zbus::fdo::Error::Failed("Keyboard server is not running".into()))?;
        let ready = devices.get(address, |state| state.map(|state| state.is_ready()).unwrap_or(false)).await;
        if !ready {
            return Err(zbus::fdo::Error::Failed(format!("Device {} is not connected or has not enabled keyboard input", address)));
        }

        text::type_text(&self.keyboard, Target::Target(address), content, delay_ms).await
            .map_err(text_error_to_dbus)
    }
}

#[derive(Debug)]
enum Error {
    Connection(zbus::Error),
    Bluekey(BluekeyError),
    Argument(String),
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), ()> {
    dameon().await.map_err(|error| match error {
        Error::Connection(error) => eprintln!("Error connecting to zbus: ${}", error),
        Error::Bluekey(error) => eprintln!("Error in Bluekey: ${}", error),
        Error::Argument(error) => eprintln!("${}", error)
    })
}

async fn dameon() -> Result<(), Error> {
    env_logger::init();

    let mut args = std::env::args().skip(1);
    let bus = match args.next().as_deref() {
        Some("--system") => Bus::System,
        None => Bus::User,

        Some(arg) => {
            return Err(Error::Argument(format!("Invalid argument: {}", arg)))
        }
    };

    let session = bluer::Session::new().await.unwrap();
    let adapter = Arc::new(session.default_adapter().await.unwrap());

    let keyboard = Arc::new(Keyboard::new(adapter.clone()));
    let mouse = Arc::new(Mouse::new(adapter.clone()));
    let error = Bluekey::run(adapter.clone(), keyboard, mouse, bus).await;

    match error {
        Ok(bluekey_error) => Err(Error::Bluekey(bluekey_error)),
        Err(error) => Err(Error::Connection(error))
    }
    

}

#[cfg(test)]
mod send_text_tests {
    use super::*;
    use blueshare::bluetooth::keyboard::KeyboardDeliveryError;

    #[test]
    fn invalid_text_maps_to_dbus_invalid_args() {
        let error = text_error_to_dbus(text::TextError::UnsupportedCharacter {
            character: 'é',
            position: 2,
        });
        assert!(matches!(error, zbus::fdo::Error::InvalidArgs(_)));
    }

    #[test]
    fn excessive_delay_maps_to_dbus_invalid_args() {
        let error = text_error_to_dbus(text::TextError::DelayTooLong {
            requested_ms: text::MAX_DELAY_MS + 1,
            maximum_ms: text::MAX_DELAY_MS,
        });
        assert!(matches!(error, zbus::fdo::Error::InvalidArgs(_)));
    }

    #[test]
    fn delivery_failure_maps_to_dbus_failed() {
        let error = text_error_to_dbus(text::TextError::DeliveryFailed(
            KeyboardDeliveryError::TargetDisconnected,
        ));
        assert!(matches!(error, zbus::fdo::Error::Failed(_)));
    }
}