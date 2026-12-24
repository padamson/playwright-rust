use playwright_rs::protocol::WaitForFunctionOptions;

#[tokio::test]
async fn wait_for_function_resolves_when_page_state_becomes_truthy() {
    crate::common::with_page(async |page| {
        page.set_content(
            "<script>window.ready = false; setTimeout(() => { window.ready = 42; }, 300);</script>",
            None,
        )
        .await
        .expect("set_content");

        let handle = page
            .wait_for_function("() => window.ready", None)
            .await
            .expect("should resolve once window.ready is truthy");

        // The handle carries the expression's value, not just the fact it fired.
        let value: i64 = handle
            .json_value()
            .await
            .expect("read handle value")
            .as_i64()
            .expect("value should be the number assigned");
        assert_eq!(value, 42);
    })
    .await;
}

#[tokio::test]
async fn wait_for_function_times_out_when_never_truthy() {
    crate::common::with_page(async |page| {
        page.set_content("<script>window.ready = false;</script>", None)
            .await
            .expect("set_content");

        let result = page
            .wait_for_function(
                "() => window.ready",
                WaitForFunctionOptions::default().timeout(1000.0),
            )
            .await;

        assert!(
            result.is_err(),
            "an expression that never becomes truthy should time out"
        );
    })
    .await;
}

#[tokio::test]
async fn wait_for_function_polling_interval_sees_off_frame_state() {
    crate::common::with_page(async |page| {
        // Exercises the pollingInterval wire path end-to-end on the page-global
        // form (the only form the driver reads it on). This headless page still
        // fires rAF, so this pins acceptance, not that rAF polling would fail.
        page.set_content(
            "<script>window.v = 0; setInterval(() => { window.v++; }, 50);</script>",
            None,
        )
        .await
        .expect("set_content");

        page.wait_for_function(
            "() => window.v > 3",
            WaitForFunctionOptions::default()
                .polling_interval(20.0)
                .timeout(5000.0),
        )
        .await
        .expect("interval polling should observe the counter");
    })
    .await;
}

#[tokio::test]
async fn locator_wait_for_function_receives_the_matched_element() {
    crate::common::with_page(async |page| {
        // The flag flips in the same synchronous callback as the state, so any
        // poll that observes `done` necessarily observes `__flipped` too.
        page.set_content(
            "<div id='target' data-state='pending'>x</div>\
         <script>window.__flipped = false; \
           setTimeout(() => { \
             document.getElementById('target').dataset.state = 'done'; \
             window.__flipped = true; \
           }, 300);</script>",
            None,
        )
        .await
        .expect("set_content");

        // Bare arrow on purpose: a client-side isFunction guess resolves this
        // vacuously. Asking the page whether the flip had happened pins that the
        // wait actually waited, without measuring wall-clock here: the timer
        // starts when set_content runs the script, not when set_content returns,
        // so a host-side elapsed check silently loses whatever the round trip
        // cost and fails under load.
        page.locator("#target")
            .wait_for_function("el => el.dataset.state === 'done'", None)
            .await
            .expect("should resolve once the bound element reaches the state");

        let flipped: bool = page
            .evaluate("() => window.__flipped", ())
            .await
            .expect("probe the flip flag");
        assert!(
            flipped,
            "resolved before the state flip: the expression cannot have run against the element"
        );
    })
    .await;
}

#[tokio::test]
async fn locator_wait_for_function_awaits_a_promise_from_the_predicate() {
    crate::common::with_page(async |page| {
        page.set_content("<div id='target'>no</div>", None)
            .await
            .expect("set_content");
        let target = page.locator("#target");

        let err = target
            .wait_for_function(
                "async el => el.textContent === 'yes'",
                WaitForFunctionOptions::default().timeout(250.0),
            )
            .await
            .expect_err("a promise resolving to false is not truthy");
        assert_eq!(
            crate::common::timeout_ms_in(&err),
            Some(250.0),
            "unexpected error: {err}"
        );

        target
            .wait_for_function(
                "async el => { \
               await new Promise(r => setTimeout(r, 10)); \
               const result = el.textContent === 'yes'; \
               el.textContent = 'yes'; \
               return result; \
             }",
                None,
            )
            .await
            .expect("resolves on the poll after the predicate flips the text");
        assert_eq!(
            target.text_content().await.expect("text_content"),
            Some("yes".to_string())
        );
    })
    .await;
}

#[tokio::test]
async fn locator_wait_for_function_fails_when_the_predicate_rejects() {
    crate::common::with_page(async |page| {
        page.set_content("<div id='target'>no</div>", None)
            .await
            .expect("set_content");

        let err = page
            .locator("#target")
            .wait_for_function("async () => { throw new Error('async oh my'); }", None)
            .await
            .expect_err("a rejected promise fails the wait");
        assert!(
            err.to_string().contains("async oh my"),
            "unexpected error: {err}"
        );
    })
    .await;
}

#[tokio::test]
async fn wait_for_function_returns_element_results_as_handles() {
    crate::common::with_page(async |page| {
        // The classic wait-until-element-exists form. The driver returns the
        // element as an ElementHandle (a JSHandle subtype on the wire), which
        // must come back usable, not as a type error.
        page.set_content(
            "<script>setTimeout(() => {\
           const d = document.createElement('div');\
           d.className = 'ready';\
           d.textContent = 'here';\
           document.body.appendChild(d);\
         }, 200);</script>",
            None,
        )
        .await
        .expect("set_content");

        let handle = page
            .wait_for_function("() => document.querySelector('.ready')", None)
            .await
            .expect("an element-valued result should resolve to a handle");

        let text = handle
            .get_property("textContent")
            .await
            .expect("read textContent off the element handle")
            .json_value()
            .await
            .expect("json value");
        assert_eq!(text.as_str(), Some("here"));
    })
    .await;
}
