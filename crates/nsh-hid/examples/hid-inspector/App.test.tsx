import { expect, open, test } from "nsh/test";

test("parses preset HID descriptors, round-trips report codec, visualizes gamepad state, and probes host devices", async () => {
  const app = await open("./App.tsx", { platform: "linux", width: 1040, height: 720 });

  await app.waitFor("text:HID & Gamepad Studio");
  await app.waitUntil(
    () => app.texts().some((line) => line === "Primary: Generic Desktop / Gamepad"),
    { timeout: 5000 },
  );
  expect(app.texts().some((line) => line.includes("Report IDs: Yes"))).toBe(true);

  // Switch preset to Boot Mouse and verify descriptor tree parsing
  await app.press("Boot Mouse");
  await app.waitUntil(
    () => app.texts().some((line) => line === "Primary: Generic Desktop / Mouse"),
    { timeout: 5000 },
  );
  expect(app.texts().some((line) => line.includes("32 bits (4 payload / 4 wire bytes)"))).toBe(true);

  // Switch preset to Consumer Control
  await app.press("Consumer Control");
  await app.waitUntil(
    () => app.texts().some((line) => line === "Primary: Consumer / Consumer Control"),
    { timeout: 5000 },
  );

  // Switch to Report Codec tab and verify bit-exact round-trip
  await app.press("Report Codec");
  await app.waitFor("text:Bit-Exact Report Codec Round-Trip");
  expect(app.texts().some((line) => line === "Round-Trip Exact")).toBe(true);

  await app.press("Profile: Extremes");
  await app.waitUntil(
    () => app.texts().some((line) => line === "Round-Trip Exact"),
    { timeout: 5000 },
  );

  // Switch to Gamepad Visualizer tab and verify sticks, triggers, hat, buttons, and deadzone toggles
  await app.press("Gamepad Visualizer");
  await app.waitFor("text:Dual-Stick Gamepad Studio");
  expect(app.texts().some((line) => line.includes("Hat: northEast · Buttons: [1, 4]"))).toBe(true);
  expect(app.texts().some((line) => line === "Right Stick: (0.000, 0.000)")).toBe(true);

  // Toggle scenario to low-amplitude stick drift (zeroed inside radial deadzone)
  await app.press("Scenario: active");
  await app.waitUntil(
    () => app.texts().some((line) => line === "Left Stick: (0.000, 0.000)"),
    { timeout: 5000 },
  );
  expect(app.texts().some((line) => line.includes("Hat: center · Buttons: []"))).toBe(true);

  // Toggle deadzone mode to axial
  await app.press("Deadzone: radial");
  await app.waitFor("text:Deadzone: axial");

  // Switch to Host Devices & Hotplug tab and exercise listDevices + HidWatcher start/stop
  await app.press("Host Devices & Hotplug");
  await app.waitFor("text:Host HID Enumeration & Hotplug Watcher");
  await app.press("Toggle Hotplug Watcher");
  await app.waitUntil(
    () => app.texts().some((line) => line.includes("Watcher active")),
    { timeout: 5000 },
  );
  await app.press("Toggle Hotplug Watcher");
  await app.waitUntil(
    () => app.texts().some((line) => line.includes("Watcher stopped")),
    { timeout: 5000 },
  );
});
