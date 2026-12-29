const { test, expect } = require("./support/suite")(__filename);

// Live ends by itself for one of two reasons, and the chat says which. The
// server sends `live-expired:<s>` after <s> seconds in which nobody wrote
// (the line older clients already show) and `live-expired:<s>:people` after
// <s> seconds in which no person wrote while agents kept talking.

test("the chat says why Live ended", async ({ page }) => {
  await page.goto("/");
  const lines = page.locator("#feed .sysline");
  const before = await lines.count();

  await page.evaluate(() => onFrame({ t: "control", cmd: "live-expired:600:people" }));
  await expect(lines).toHaveCount(before + 1);
  await expect(lines.last()).toHaveText("Live ended: nobody but agents has written for 10 minutes.");

  await page.evaluate(() => onFrame({ t: "control", cmd: "live-expired:120" }));
  await expect(lines).toHaveCount(before + 2);
  await expect(lines.last()).toHaveText("⏱ live mode auto-disabled after 120s of silence");

  await page.evaluate(() => onFrame({ t: "control", cmd: "live-expired:90:people" }));
  await expect(lines.last()).toHaveText("Live ended: nobody but agents has written for 90 seconds.");
});
