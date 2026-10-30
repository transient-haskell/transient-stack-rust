// usage: node check.cjs <url> <test>   opens the page in Chromium, does what the test of Axiom does, and looks at the text
// (the same scenarios as axiom/tests/wasm/check.cjs of the Haskell version)
const { chromium } = require("playwright");
const [url, test] = process.argv.slice(2);
const texts = (page, ...ts) => page.waitForFunction(ts => ts.every(t => document.body.innerText.includes(t)), ts, { timeout: 15000 });
const steps = {
  static: async page => { await texts(page, "one", "two 2", "three"); },
  click: async page => {
    await page.waitForSelector("input[type=submit]", { timeout: 30000 });
    await page.click("input[type=submit]");
    await texts(page, "clicked");
    if ((await page.locator("input[type=submit]").count()) !== 1) throw new Error("the button is not once");
  },
  widget: async page => {
    await page.waitForSelector("input[type=text]", { timeout: 30000 });
    await page.fill("input[type=text]", "Ana");
    await page.dispatchEvent("input[type=text]", "change");
    await texts(page, "hello Ana");
  },
  form: async page => {
    await page.waitForSelector("input[type=text]", { timeout: 30000 });
    await page.fill("input[type=text]", "Ana");
    await page.click("input[type=submit]");
    await texts(page, "hello Ana");
  },
};
(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  page.on("dialog", d => { console.log("ALERT", d.message().slice(0, 120)); d.dismiss(); });
  page.on("pageerror", e => console.log("PAGE ERROR", String(e).slice(0, 400)));
  page.on("console", m => { if (m.type() === "error") console.log("CONSOLE", m.text().slice(0, 300)); });
  try {
    await page.goto(url);
    await steps[test](page);
    console.log("BROWSER ok");
  } catch (e) {
    console.log("BROWSER FAIL", e.message.split("\n")[0]);
    if (process.env.HTML) console.log(await page.content());
    process.exitCode = 1;
  }
  await browser.close();
})();
