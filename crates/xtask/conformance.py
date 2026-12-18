"""Run the conformance cases through playwright-python.

`cargo run -p xtask -- capture-conformance` runs this against a browser
server that logs what it receives, and writes the log out as the fixture
the `conformance` integration test compares playwright-rust with. Keep the
cases in step with `run_cases` in
`crates/playwright/tests/integration/conformance.rs`.

Usage: conformance.py <ws-endpoint> <page-html>
"""

import asyncio
import re
import sys

from playwright.async_api import async_playwright, expect


async def run_cases(page, html):
    async def case(name):
        await page.set_content(html)
        await page.evaluate(f"'conformance:start:{name}'")

    async def end():
        await page.evaluate("'conformance:end'")

    page.set_default_timeout(5000)
    page.set_default_navigation_timeout(7000)

    await case("bounding_box")
    await page.locator("#box").bounding_box()
    await end()

    await case("click")
    await page.locator("#go").click()
    await end()

    await case("count")
    await page.locator("li").count()
    await end()

    await case("evaluate_value")
    await page.evaluate("document.title")
    await end()

    await case("expect_page_to_have_title")
    await expect(page).to_have_title("")
    await end()

    await case("expect_page_to_have_title_regex")
    await expect(page).to_have_title(re.compile("^$"))
    await end()

    await case("expect_page_to_have_url")
    await expect(page).to_have_url("about:blank")
    await end()

    await case("expect_page_to_have_url_regex")
    await expect(page).to_have_url(re.compile("^about:"))
    await end()

    await case("expect_page_to_match_aria_snapshot")
    await expect(page).to_match_aria_snapshot('- button "go"')
    await end()

    await case("expect_to_be_checked")
    await expect(page.locator("#on")).to_be_checked()
    await end()

    await case("expect_to_be_disabled")
    await expect(page.locator("#off")).to_be_disabled()
    await end()

    await case("expect_to_be_editable")
    await expect(page.locator("#field")).to_be_editable()
    await end()

    await case("expect_to_be_enabled")
    await expect(page.locator("#go")).to_be_enabled()
    await end()

    await case("expect_to_contain_text")
    await expect(page.locator("#box")).to_contain_text("bo")
    await end()

    await case("expect_to_contain_text_regex")
    await expect(page.locator("#box")).to_contain_text(re.compile("o"))
    await end()

    await case("expect_to_be_hidden")
    await expect(page.locator("#hidden")).to_be_hidden()
    await end()

    await case("expect_to_be_visible")
    await expect(page.locator("#box")).to_be_visible()
    await end()

    await case("expect_to_have_attribute")
    await expect(page.locator("#link")).to_have_attribute("data-kind", "link")
    await end()

    await case("expect_to_have_class")
    await expect(page.locator("#box")).to_have_class("box")
    await end()

    await case("expect_to_have_class_regex")
    await expect(page.locator("#box")).to_have_class(re.compile("^bo"))
    await end()

    await case("expect_to_have_css")
    await expect(page.locator("#box")).to_have_css("width", "10px")
    await end()

    await case("expect_to_have_css_pseudo")
    await expect(page.locator("#box")).to_have_css("content", "none", pseudo="before")
    await end()

    await case("expect_to_have_css_regex")
    await expect(page.locator("#box")).to_have_css("width", re.compile("px$"))
    await end()

    await case("expect_to_have_count")
    await expect(page.locator("li")).to_have_count(2)
    await end()

    await case("expect_to_have_inner_text")
    await expect(page.locator("#box")).to_have_text("box", use_inner_text=True)
    await end()

    await case("expect_to_have_text")
    await expect(page.locator("#box")).to_have_text("box")
    await end()

    await case("expect_to_have_text_regex")
    await expect(page.locator("#box")).to_have_text(re.compile("^bo"))
    await end()

    await case("expect_to_have_value")
    await expect(page.locator("#field")).to_have_value("")
    await end()

    await case("expect_to_have_value_regex")
    await expect(page.locator("#field")).to_have_value(re.compile("^$"))
    await end()

    await case("expect_to_be_unchecked")
    await expect(page.locator("#unset")).to_be_checked(checked=False)
    await end()

    await case("expect_not_to_be_checked")
    await expect(page.locator("#unset")).not_to_be_checked()
    await end()

    await case("get_attribute")
    await page.locator("#link").get_attribute("data-kind")
    await end()

    await case("inner_html")
    await page.locator("#box").inner_html()
    await end()

    await case("inner_text")
    await page.locator("#box").inner_text()
    await end()

    await case("is_hidden")
    await page.locator("#hidden").is_hidden()
    await end()

    await case("is_visible")
    await page.locator("#box").is_visible()
    await end()

    await case("keyboard_press")
    await page.keyboard.press("Tab")
    await end()

    await case("press")
    await page.locator("#field").press("Enter")
    await end()

    await case("press_sequentially")
    await page.locator("#field").press_sequentially("ab", delay=10)
    await end()

    await case("select_option")
    await page.locator("#pick").select_option("2")
    await end()

    await case("set_viewport_size")
    await page.set_viewport_size({"width": 800, "height": 600})
    await end()

    await case("text_content")
    await page.locator("#box").text_content()
    await end()

    await case("wait_for_load_state")
    await page.wait_for_load_state()
    await end()

    await case("wait_for_url")
    await page.wait_for_url("about:blank")
    await end()

    # Last, since it leaves about:blank.
    await case("goto")
    await page.goto("data:text/html,<p>x</p>")
    await end()


async def main(endpoint, html):
    async with async_playwright() as p:
        browser = await p.chromium.connect(endpoint)
        try:
            await run_cases(await browser.new_page(), html)
        finally:
            await browser.close()


if __name__ == "__main__":
    asyncio.run(main(sys.argv[1], sys.argv[2]))
