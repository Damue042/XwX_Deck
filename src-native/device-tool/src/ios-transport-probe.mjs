// Run from the installed XCUITest driver so the probe uses the same transports as a session.
const timer = setTimeout(() => process.exit(2), 4000);
try {
  const { Services } = await import('appium-ios-remotexpc');
  const { tunnel, usbmux } = await Services.getAvailableTransports(process.argv[1], [], { tunnelWaitMs: 0 });
  process.exitCode = usbmux || (process.argv[2] === 'true' && tunnel) ? 0 : 1;
} catch {
  // Older and externally managed drivers can still try a real session.
  process.exitCode = 2;
} finally {
  clearTimeout(timer);
}
