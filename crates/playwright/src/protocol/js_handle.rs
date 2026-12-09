// JSHandle protocol object
//
// Represents a handle to an in-browser JavaScript value.
// JSHandles are created via frame.evaluate_handle() and jshandle.get_property().
//
// Architecture:
// - ChannelOwner with GUID like "JSHandle@abc123"
// - Methods communicate via JSON-RPC over the channel
// - ElementHandle is conceptually a subtype but kept separate in this Rust implementation
//
// See: <https://playwright.dev/docs/api/class-jshandle>

use crate::error::Result;
use crate::protocol::evaluate_conversion::{
    parse_evaluate_result, parse_result, serialize_evaluate_argument,
};
use crate::server::channel_owner::{ChannelOwner, ChannelOwnerImpl, ParentOrConnection};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

/// JSHandle represents an in-browser JavaScript object.
///
/// JSHandles are created via [`Frame::evaluate_handle`](crate::protocol::Frame::evaluate_handle)
/// and [`JSHandle::get_property`]. Unlike `evaluate`, which serializes the return value,
/// `evaluate_handle` returns a live handle to the in-browser object.
///
/// # Example
///
/// ```no_run
/// # use playwright_rs::protocol::Playwright;
/// # #[tokio::main]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let playwright = Playwright::launch().await?;
/// let browser = playwright.chromium().launch().await?;
/// let page = browser.new_page().await?;
/// page.goto("https://example.com", None).await?;
///
/// let frame = page.main_frame().await?;
/// let handle = frame.evaluate_handle("() => ({ name: 'test' })", ()).await?;
///
/// // Get the JSON-serializable value
/// let value = handle.json_value().await?;
/// assert_eq!(value["name"], "test");
///
/// // Get a specific property
/// let name_handle = handle.get_property("name").await?;
/// let name = name_handle.json_value().await?;
/// assert_eq!(name, "test");
///
/// // Release the handle
/// handle.dispose().await?;
///
/// browser.close().await?;
/// # Ok(())
/// # }
/// ```
///
/// See: <https://playwright.dev/docs/api/class-jshandle>
#[derive(Clone)]
pub struct JSHandle {
    base: ChannelOwnerImpl,
}

/// A handle as a response names it.
#[derive(Deserialize)]
struct HandleRef {
    guid: String,
}

impl JSHandle {
    /// Resolves a response-referenced guid to a `JSHandle`, accepting any
    /// wire subtype.
    pub(crate) async fn wait_for(
        connection: &Arc<dyn crate::server::connection::ConnectionLike>,
        guid: &str,
    ) -> Result<JSHandle> {
        JSHandle::view_of(&connection.wait_for_object(guid).await?)
    }

    /// Views a registry object as a `JSHandle`, accepting any wire subtype.
    ///
    /// The driver declares handle results as `JSHandle` *or* `ElementHandle`;
    /// on the wire ElementHandle is a JSHandle subtype, so every JSHandle RPC
    /// is valid against its guid. Rust has no subtyping, so when the registry
    /// holds something other than a `JSHandle`, this returns a `JSHandle`
    /// view over the same channel instead of a `TypeMismatch` that can never
    /// succeed.
    pub(crate) fn view_of(obj: &Arc<dyn ChannelOwner>) -> Result<JSHandle> {
        if let Some(h) = obj.as_any().downcast_ref::<JSHandle>() {
            return Ok(h.clone());
        }
        let parent = obj.parent().ok_or_else(|| {
            crate::error::Error::ProtocolError(format!(
                "handle {} has no parent object",
                obj.guid()
            ))
        })?;
        JSHandle::new(
            parent,
            obj.type_name().to_string(),
            Arc::from(obj.guid()),
            obj.initializer().clone(),
        )
    }

    /// Sends `evaluateExpressionHandle` to `receiver` and resolves the handle
    /// it returns. The shared body of every `evaluate_handle`.
    pub(crate) async fn evaluate_expression_handle(
        receiver: &ChannelOwnerImpl,
        expression: &str,
        arg: impl Serialize,
    ) -> Result<Arc<JSHandle>> {
        let params = serde_json::json!({
            "expression": expression,
            "arg": serialize_evaluate_argument(&arg)?,
        });

        #[derive(Deserialize)]
        struct EvaluateHandleResponse {
            handle: HandleRef,
        }

        let response: EvaluateHandleResponse = receiver
            .channel()
            .send("evaluateExpressionHandle", params)
            .await?;
        Ok(Arc::new(
            JSHandle::wait_for(&receiver.connection(), &response.handle.guid).await?,
        ))
    }

    /// Creates a new JSHandle from protocol initialization.
    ///
    /// This is called by the object factory when the server sends a `__create__` message
    /// for a JSHandle object.
    pub fn new(
        parent: Arc<dyn ChannelOwner>,
        type_name: String,
        guid: Arc<str>,
        initializer: Value,
    ) -> Result<Self> {
        let base = ChannelOwnerImpl::new(
            ParentOrConnection::Parent(parent),
            type_name,
            guid,
            initializer,
        );

        Ok(Self { base })
    }

    /// Returns the JSON-serializable value of this handle.
    ///
    /// Serializes the JavaScript object to JSON. If the object has circular references
    /// or is not JSON-serializable (e.g., a DOM element), this will return an error.
    ///
    /// See: <https://playwright.dev/docs/api/class-jshandle#js-handle-json-value>
    pub async fn json_value(&self) -> Result<Value> {
        #[derive(Deserialize)]
        struct JsonValueResponse {
            value: Value,
        }

        let response: JsonValueResponse = self
            .base
            .channel()
            .send("jsonValue", serde_json::json!({}))
            .await?;

        Ok(parse_result(&response.value))
    }

    /// Returns a JSHandle for a named property of this object.
    ///
    /// # Arguments
    ///
    /// * `name` - The property name to retrieve
    ///
    /// # Errors
    ///
    /// Returns an error if the handle has been disposed or communication
    /// with the browser fails.
    ///
    /// See: <https://playwright.dev/docs/api/class-jshandle#js-handle-get-property>
    pub async fn get_property(&self, name: &str) -> Result<Arc<JSHandle>> {
        #[derive(Deserialize)]
        struct GetPropertyResponse {
            handle: HandleRef,
        }

        let response: GetPropertyResponse = self
            .base
            .channel()
            .send(
                "getProperty",
                serde_json::json!({
                    "name": name
                }),
            )
            .await?;

        Ok(Arc::new(
            JSHandle::wait_for(&self.base.connection(), &response.handle.guid).await?,
        ))
    }

    /// Returns a map of all enumerable own properties of this object.
    ///
    /// Each value in the map is a [`JSHandle`] for the property value.
    ///
    /// # Errors
    ///
    /// Returns an error if the handle has been disposed or communication
    /// with the browser fails.
    ///
    /// See: <https://playwright.dev/docs/api/class-jshandle#js-handle-get-properties>
    pub async fn get_properties(&self) -> Result<HashMap<String, Arc<JSHandle>>> {
        #[derive(Deserialize)]
        struct PropertyEntry {
            name: String,
            value: HandleRef,
        }
        #[derive(Deserialize)]
        struct GetPropertiesResponse {
            properties: Vec<PropertyEntry>,
        }

        let response: GetPropertiesResponse = self
            .base
            .channel()
            .send("getPropertyList", serde_json::json!({}))
            .await?;

        let connection = self.base.connection();
        let mut map = HashMap::new();

        for entry in response.properties {
            let handle = JSHandle::wait_for(&connection, &entry.value.guid).await?;
            map.insert(entry.name, Arc::new(handle));
        }

        Ok(map)
    }

    /// Evaluates a JavaScript expression with this handle as the first argument.
    ///
    /// Returns the deserialized result of the expression.
    ///
    /// # Arguments
    ///
    /// * `expression` - JavaScript expression (function or expression string)
    /// * `arg` - Any `Serialize` value, passed after the handle: `()` for
    ///   none, a tuple for several (it arrives as an array).
    ///
    /// # Errors
    ///
    /// Returns an error if the JavaScript expression throws,
    /// [`Error::InvalidArgument`](crate::error::Error::InvalidArgument) if
    /// `arg` does not serialize, and [`Error::Json`](crate::error::Error::Json)
    /// if the result does not deserialize into `R`.
    ///
    /// See: <https://playwright.dev/docs/api/class-jshandle#js-handle-evaluate>
    pub async fn evaluate<R>(&self, expression: &str, arg: impl Serialize) -> Result<R>
    where
        R: DeserializeOwned,
    {
        let params = serde_json::json!({
            "expression": expression,
            "arg": serialize_evaluate_argument(&arg)?,
        });

        #[derive(Deserialize)]
        struct EvaluateResult {
            value: Value,
        }

        let result: EvaluateResult = self
            .base
            .channel()
            .send("evaluateExpression", params)
            .await?;

        parse_evaluate_result(&result.value)
    }

    /// Evaluates a JavaScript expression returning a new JSHandle.
    ///
    /// Unlike [`evaluate`](JSHandle::evaluate) which deserializes the result,
    /// this returns a handle to the in-browser object.
    ///
    /// # Arguments
    ///
    /// * `expression` - JavaScript expression (function or expression string)
    /// * `arg` - Any `Serialize` value, passed after the handle: `()` for
    ///   none, a tuple for several (it arrives as an array).
    ///
    /// # Errors
    ///
    /// Returns an error if the JavaScript expression throws, and
    /// [`Error::InvalidArgument`](crate::error::Error::InvalidArgument) if
    /// `arg` does not serialize.
    ///
    /// See: <https://playwright.dev/docs/api/class-jshandle#js-handle-evaluate-handle>
    pub async fn evaluate_handle(
        &self,
        expression: &str,
        arg: impl Serialize,
    ) -> Result<Arc<JSHandle>> {
        JSHandle::evaluate_expression_handle(&self.base, expression, arg).await
    }

    /// Releases this handle and frees the associated browser resources.
    ///
    /// After calling `dispose()`, the handle is no longer valid.
    ///
    /// See: <https://playwright.dev/docs/api/class-jshandle#js-handle-dispose>
    pub async fn dispose(&self) -> Result<()> {
        self.base
            .channel()
            .send_no_result("dispose", serde_json::json!({}))
            .await
    }

    /// Returns this handle as an [`ElementHandle`](crate::protocol::ElementHandle)
    /// when it points to a DOM element, and `None` otherwise.
    ///
    /// See: <https://playwright.dev/docs/api/class-jshandle#js-handle-as-element>
    pub fn as_element(&self) -> Option<Arc<crate::protocol::ElementHandle>> {
        (self.base.type_name() == "ElementHandle")
            .then(|| Arc::new(crate::protocol::ElementHandle::from_base(self.base.clone())))
    }

    /// Returns this handle's guid when it points to a DOM element, and `None`
    /// otherwise.
    #[deprecated(
        since = "0.22.0",
        note = "use `as_element`, which returns the `ElementHandle` rather than its guid"
    )]
    pub fn as_element_type_name(&self) -> Option<&str> {
        if self.base.type_name() == "ElementHandle" {
            Some(self.base.guid())
        } else {
            None
        }
    }
}

impl ChannelOwner for JSHandle {
    fn guid(&self) -> &str {
        self.base.guid()
    }

    fn type_name(&self) -> &str {
        self.base.type_name()
    }

    fn parent(&self) -> Option<Arc<dyn ChannelOwner>> {
        self.base.parent()
    }

    fn connection(&self) -> Arc<dyn crate::server::connection::ConnectionLike> {
        self.base.connection()
    }

    fn initializer(&self) -> &Value {
        self.base.initializer()
    }

    fn channel(&self) -> &crate::server::channel::Channel {
        self.base.channel()
    }

    fn dispose(&self, reason: crate::server::channel_owner::DisposeReason) {
        self.base.dispose(reason)
    }

    fn adopt(&self, child: Arc<dyn ChannelOwner>) {
        self.base.adopt(child)
    }

    fn add_child(&self, guid: Arc<str>, child: Arc<dyn ChannelOwner>) {
        self.base.add_child(guid, child)
    }

    fn remove_child(&self, guid: &str) {
        self.base.remove_child(guid)
    }

    fn on_event(&self, _method: &str, _params: Value) {
        // JSHandle has no events
    }

    fn was_collected(&self) -> bool {
        self.base.was_collected()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl std::fmt::Debug for JSHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JSHandle")
            .field("guid", &self.guid())
            .finish()
    }
}
