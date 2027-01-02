const { test, expect } = require("@playwright/test");

test("example page responds to its button", async ({ page }) => {
    await page.setContent('<button onclick="this.textContent = \'Done\'">Start</button>');
    const button = page.getByRole("button", { name: "Start" });
    await button.click();
    await expect(button).toHaveText("Done");
});
