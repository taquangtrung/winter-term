//! The Secret Service (GNOME Keyring, KWallet), spoken to over the session
//! bus.
//!
//! An item carries the attributes `service` and `username` and lives in the
//! default collection. Secrets travel the bus unencrypted (the `plain`
//! algorithm): the bus is the user's own, and any program of the user's may
//! ask the service for them anyway.

use std::collections::HashMap;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

// ========================================================================
// Constants
// ========================================================================

/// The attribute naming the service an item belongs to.
const ATTRIBUTE_SERVICE: &str = "service";

/// The attribute naming an item's account.
const ATTRIBUTE_USERNAME: &str = "username";

/// The well-known name the Secret Service answers on.
const BUS_NAME: &str = "org.freedesktop.secrets";

/// The interface of a collection of items.
const COLLECTION: &str = "org.freedesktop.Secret.Collection";

/// What a secret written here holds.
const CONTENT_TYPE: &str = "text/plain";

/// The alias of the collection new items go to, the user's login keyring.
const DEFAULT_ALIAS: &str = "default";

/// The interface of one item.
const ITEM: &str = "org.freedesktop.Secret.Item";

/// The item property holding its search attributes.
const ITEM_ATTRIBUTES: &str = "org.freedesktop.Secret.Item.Attributes";

/// The item property holding the name a keyring manager shows.
const ITEM_LABEL: &str = "org.freedesktop.Secret.Item.Label";

/// The path a method answers with when it needs no prompt, and `ReadAlias`
/// with when there is no such collection.
const NONE: &str = "/";

/// The algorithm secrets travel in: as they are.
const PLAIN: &str = "plain";

/// The interface of a prompt the service shows the user.
const PROMPT: &str = "org.freedesktop.Secret.Prompt";

/// The interface of the service itself.
const SERVICE: &str = "org.freedesktop.Secret.Service";

/// The service's object.
const SERVICE_PATH: &str = "/org/freedesktop/secrets";

// ========================================================================
// Data Structures
// ========================================================================

/// A secret as the bus carries it: its session, the algorithm's parameters
/// (none for `plain`), its value, and its content type.
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// A connection to the Secret Service with a session open on it, closed
/// when the connection drops.
struct Bus {
    connection: Connection,
    session: OwnedObjectPath,
}

// ========================================================================
// Bus Implementations
// ========================================================================

impl Bus {
    /// Connects to the session bus and opens a `plain` session.
    fn open() -> zbus::Result<Self> {
        let connection = Connection::session()?;
        let service = Proxy::new(&connection, BUS_NAME, SERVICE_PATH, SERVICE)?;
        let (_, session): (OwnedValue, OwnedObjectPath) =
            service.call("OpenSession", &(PLAIN, Value::from("")))?;
        Ok(Self {
            connection,
            session,
        })
    }

    /// The object at `path` behind `interface`.
    fn proxy<'a>(&'a self, path: &'a str, interface: &'a str) -> zbus::Result<Proxy<'a>> {
        Proxy::new(&self.connection, BUS_NAME, path, interface)
    }

    /// The items filed as `account` of `service`, unlocked.
    fn items(&self, service: &str, account: &str) -> zbus::Result<Vec<OwnedObjectPath>> {
        let attributes = attributes(service, account);
        let (mut unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = self
            .proxy(SERVICE_PATH, SERVICE)?
            .call("SearchItems", &(attributes,))?;
        if !locked.is_empty() {
            self.unlock(&locked)?;
            unlocked.extend(locked);
        }
        Ok(unlocked)
    }

    /// Unlocks `objects`, asking the user when the service needs to.
    fn unlock(&self, objects: &[OwnedObjectPath]) -> zbus::Result<()> {
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = self
            .proxy(SERVICE_PATH, SERVICE)?
            .call("Unlock", &(objects,))?;
        self.complete(&prompt)
    }

    /// Shows `prompt` and waits for the user to answer it, unless the
    /// method that gave it needed none.
    fn complete(&self, prompt: &OwnedObjectPath) -> zbus::Result<()> {
        if prompt.as_str() == NONE {
            return Ok(());
        }
        let proxy = self.proxy(prompt.as_str(), PROMPT)?;
        let mut completed = proxy.receive_signal("Completed")?;
        proxy.call_method("Prompt", &("",))?;
        let answer = completed
            .next()
            .ok_or_else(|| zbus::Error::Failure("the prompt went away".into()))?;
        let (dismissed, _): (bool, OwnedValue) = answer.body().deserialize()?;
        match dismissed {
            true => Err(zbus::Error::Failure("the prompt was dismissed".into())),
            false => Ok(()),
        }
    }

    /// The collection new items go to, unlocked.
    fn default_collection(&self) -> zbus::Result<OwnedObjectPath> {
        let collection: OwnedObjectPath = self
            .proxy(SERVICE_PATH, SERVICE)?
            .call("ReadAlias", &(DEFAULT_ALIAS,))?;
        if collection.as_str() == NONE {
            return Err(zbus::Error::Failure("there is no default keyring".into()));
        }
        self.unlock(std::slice::from_ref(&collection))?;
        Ok(collection)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The secret filed as `account` of `service`, `None` when none is.
pub(super) fn read(service: &str, account: &str) -> Result<Option<String>, String> {
    let bus = Bus::open().map_err(|e| e.to_string())?;
    let items = bus.items(service, account).map_err(|e| e.to_string())?;
    let Some(item) = items.first() else {
        return Ok(None);
    };
    let (_, _, value, _): Secret = bus
        .proxy(item.as_str(), ITEM)
        .and_then(|item| item.call("GetSecret", &(&bus.session,)))
        .map_err(|e| e.to_string())?;
    String::from_utf8(value)
        .map(Some)
        .map_err(|_| "the secret is not text".to_string())
}

/// Files `value` as `account` of `service`, in place of any kept.
pub(super) fn write(service: &str, account: &str, value: &str) -> Result<(), String> {
    let bus = Bus::open().map_err(|e| e.to_string())?;
    let collection = bus.default_collection().map_err(|e| e.to_string())?;
    let properties = HashMap::from([
        (ITEM_LABEL, Value::from(format!("{account}@{service}"))),
        (ITEM_ATTRIBUTES, Value::from(attributes(service, account))),
    ]);
    let secret = (
        &bus.session,
        Vec::<u8>::new(),
        value.as_bytes(),
        CONTENT_TYPE,
    );
    let replace = true;
    let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = bus
        .proxy(collection.as_str(), COLLECTION)
        .and_then(|collection| collection.call("CreateItem", &(properties, secret, replace)))
        .map_err(|e| e.to_string())?;
    bus.complete(&prompt).map_err(|e| e.to_string())
}

/// Forgets the secret filed as `account` of `service`; nothing to forget
/// is no error.
pub(super) fn delete(service: &str, account: &str) -> Result<(), String> {
    let bus = Bus::open().map_err(|e| e.to_string())?;
    for item in bus.items(service, account).map_err(|e| e.to_string())? {
        let prompt: OwnedObjectPath = bus
            .proxy(item.as_str(), ITEM)
            .and_then(|item| item.call("Delete", &()))
            .map_err(|e| e.to_string())?;
        bus.complete(&prompt).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The attributes an item filed as `account` of `service` carries.
fn attributes<'a>(service: &'a str, account: &'a str) -> HashMap<&'a str, &'a str> {
    HashMap::from([(ATTRIBUTE_SERVICE, service), (ATTRIBUTE_USERNAME, account)])
}
