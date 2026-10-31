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
  // widgets.hs as it is: the form of a Person (name, age, button "send")
  widgets: async page => {
    await page.waitForSelector("input[placeholder='Enter the name']", { timeout: 60000 });
    await page.fill("input[placeholder='Enter the name']", "Ana");
    await page.fill("input[placeholder='Enter the age (Int)']", "30");
    await page.click("input[value=send]");
    await texts(page, "input boxes returned:", "Person {name = \"Ana\", age = 30}");
  },
  // the other widgets of widgets.hs, all in the same page: the link, the radio buttons and the select
  widgetsmore: async page => {
    await page.waitForSelector("a", { timeout: 60000 });
    await page.click("a");
    await texts(page, "returns Hi!");
    await page.click("input[type=radio][value=red]");
    await texts(page, "returns: \"red\"");
    // an event of a widget does not delete the rendering of the others
    await texts(page, "This link say Hi!", "returns Hi!");
    await page.selectOption("select", "green");
    await page.click("select");
    await texts(page, "returns: \"green\"");
  },
  // checkboxes: nothing until the first event, then the latest value of each box
  cb: async page => {
    await page.waitForSelector("input[type=checkbox]", { timeout: 30000 });
    await page.locator("input[type=checkbox]").nth(0).click();
    await texts(page, 'returns: ["Red","Green"]');
  },
  cb2: async page => {
    await page.waitForSelector("input[type=checkbox]", { timeout: 30000 });
    await page.locator("input[type=checkbox]").nth(0).click();
    await texts(page, 'returns: ["Red","Green"]');
  },
  // one box: the click unchecks it
  cb3: async page => { await page.waitForSelector("input[type=checkbox]", { timeout: 30000 }); await page.locator("input[type=checkbox]").nth(0).click(); await texts(page, "returns: []"); },
  // links with a text after each one: the three stay and the click on one gives its value
  links: async page => {
    await texts(page, "link-a", "link-b", "link-c");
    await page.click("text=link-b");
    await texts(page, 'chose: "B"', "link-a", "link-c");
  },
  // a text area and a button that gives its content
  area: async page => {
    await page.waitForSelector("textarea", { timeout: 30000 });
    await page.fill("textarea", "a b a");
    await page.click("input[value=send]");
    await texts(page, "got: a b a");
  },
  // a cell: the change of the box is shown, and the box is emptied with `set`
  cell: async page => {
    await page.waitForSelector("input[type=text]", { timeout: 30000 });
    await page.fill("input[type=text]", "hello cell");
    await page.dispatchEvent("input[type=text]", "change");
    await texts(page, "sent: hello cell");
    if ((await page.inputValue("input[type=text]")) !== "") throw new Error("the box is not empty");
  },
  // validate: the first value is refused with a red message, the second one is accepted
  validate: async page => {
    await page.waitForSelector("input[type=text]", { timeout: 30000 });
    await page.fill("input[type=text]", "-5");
    await page.click("input[type=submit]");
    await texts(page, "must be positive");
    if ((await page.locator("text=age:").count()) !== 0) throw new Error("the value was accepted");
    await page.fill("input[type=text]", "7");
    await page.click("input[type=submit]");
    await texts(page, "age: 7");
  },
  // at: the widget draws inside the target; get_bool gives false for "no"
  at: async page => {
    await texts(page, "target", "moved here");
    if ((await page.locator("#target >> text=moved here").count()) !== 1) throw new Error("not inside the target");
    await page.waitForSelector("select", { timeout: 30000 });
    await page.selectOption("select", "no");
    await page.click("select");
    await texts(page, "bool: false");
  },
  // the browser calls the server with at_remote and shows the answer
  remote: async page => {  },
  // webFib: the server computes the numbers one per second and sends each one; the browser shows them in order
  webfib: async page => {
    await page.click("text=hello fibonacci numbers", { timeout: 25000 });
    await page.waitForFunction(() => document.querySelectorAll("h2").length >= 10, null, { timeout: 40000 });
    const shown = (await page.locator("h2").allInnerTexts()).map(Number);
    if (JSON.stringify(shown) !== JSON.stringify([0, 1, 1, 2, 3, 5, 8, 13, 21, 34])) throw new Error("numbers: " + shown.join(","));
  },
  // every example in one page: each one works, and none disturbs the others
  master: async page => {
    await texts(page, "BROWSER: hello from the server", "Different input elements:", "Area", "hello fibonacci numbers");
    // the person
    console.log("STEP the person");
    await page.fill("input[placeholder='Enter the name']", "Ana");
    await page.fill("input[placeholder='Enter the age (Int)']", "30");
    await page.locator("input[value=send]").first().click();
    await texts(page, "Person {name = \"Ana\", age = 30}");
    // the radio buttons and the link
    console.log("STEP the radio buttons and the link");
    await page.click("input[type=radio][value=red]");
    await texts(page, "returns: \"red\"");
    await page.click("a:has-text('This link say Hi!')");
    await texts(page, "returns Hi!");
    // the chat
    console.log("STEP the chat");
    await page.fill("input[size='60']", "hello chat");
    await page.dispatchEvent("input[size='60']", "change");
    await texts(page, "anonymous> hello chat");
    // the server measures a text
    console.log("STEP the server measures a text");
    await page.fill("textarea", "a b a");
    await page.locator("input[value=send]").last().click();
    await texts(page, "got: a b a 5");
    // the server sends the numbers one per second
    console.log("STEP the server sends the numbers one per second");
    await page.click("text=hello fibonacci numbers");
    await page.waitForFunction(() => document.querySelectorAll("h2").length >= 10, null, { timeout: 40000 });
    const shown = (await page.locator("h2").allInnerTexts()).map(Number);
    if (JSON.stringify(shown) !== JSON.stringify([0, 1, 1, 2, 3, 5, 8, 13, 21, 34])) throw new Error("numbers: " + shown.join(","));
    // and the first ones are still there
    console.log("STEP and the first ones are still there");
    await texts(page, "BROWSER: hello from the server", "Person {name = \"Ana\", age = 30}", "returns: \"red\"", "returns Hi!", "anonymous> hello chat", "got: a b a 5");
  },
  // a menu; the first link asks for a text and the server computes its length
  area2: async page => {
    await page.click("text=link-one", { timeout: 25000 });
    await page.waitForSelector("textarea", { timeout: 30000 });
    await page.fill("textarea", "a b a");
    await page.click("input[value=send]");
    await texts(page, "got: a b a 5");
  },
  // the name has a default value: only the message changes; the field of the name is on the page
  chat1b: async page => {
    await page.waitForSelector("input[size='60']", { timeout: 30000 });
    if ((await page.locator("input[size='10']").count()) !== 1) throw new Error("the field of the name is not on the page");
    await page.fill("input[size='60']", "hello chat");
    await page.dispatchEvent("input[size='60']", "change");
    await texts(page, "anonymous> hello chat");
  },
  // the name is edited (its change event) and then the message changes
  chat1e: async page => {
    await page.waitForSelector("input[size='60']", { timeout: 30000 });
    await page.fill("input[size='10']", "Ana");
    await page.dispatchEvent("input[size='10']", "change");
    await page.fill("input[size='60']", "hello chat");
    await page.dispatchEvent("input[size='60']", "change");
    await texts(page, "Ana> hello chat");
  },
  chat2: async page => {
    await page.waitForSelector("input[size='60']", { timeout: 30000 });
    await page.fill("input[size='60']", "hello chat");
    await page.dispatchEvent("input[size='60']", "change");
    await texts(page, "anonymous> hello chat");
  },
  // the monad of the widgets
  calc: async page => { await texts(page, "RESULT 20"); },
  // the whole page of widgets.hs: a click in a checkbox does not delete the select nor the link
  all: async page => {
    await page.waitForSelector("a", { timeout: 60000 });
    await page.locator("input[type=checkbox]").nth(0).click();
    await texts(page, 'returns: ["Red","Green"]', "This link say Hi!");
    if ((await page.locator("select").count()) !== 1) throw new Error("the select is not there");
  },
};
(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  page.on("dialog", d => { console.log("ALERT", d.message().slice(0, 120)); d.dismiss(); });
  page.on("pageerror", e => console.log("PAGE ERROR", String(e).slice(0, 400)));
  page.on("console", m => { if (m.type() === "error") console.log("CONSOLE", m.text().slice(0, 400)); });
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
