import { cleanup, computed, mount, platform, Scroll, signal, Text, View, windowSize } from "nsh";
import { Input } from "nsh/base";
import { Window } from "nsh/desktop";
import {
  Hid,
  HidWatcher,
  type DeadzoneMode,
  type DecodedReport,
  type FieldValueInput,
  type GamepadState,
  type HatDirection,
  type HidDeviceInfo,
  type HidHotplugEvent,
  type HidReportDescriptor,
  type ReportKind,
} from "nsh-hid";
import {
  Badge,
  type BadgeTone,
  EmptyState,
  KeyValueRow,
  KpiCard,
  MeterBar,
  NavItem,
  PillButton,
  SectionCard,
} from "./components";

type TabId = "descriptor" | "codec" | "gamepad" | "devices";
type PresetId = "gamepad" | "mouse" | "keyboard" | "consumer";
type CodecProfile = "sample" | "extreme" | "zero";

const PRESETS: Record<PresetId, { label: string; summary: string; hex: string }> = {
  gamepad: {
    label: "Dual-Stick Gamepad",
    summary: "Report IDs 1/2 · 16b signed sticks · 10b unaligned triggers · 4b Hat · 12 buttons",
    hex: "05010905a1018501a100093009310933093416018026ff7f751095048102a4050209c509c4150026ff03750a95028102b40939150025073500463b016514550075049501814205091901290c150025017501950c8102750495018103c085020600ff09010902150026ff00750895029102c0",
  },
  mouse: {
    label: "Boot Mouse",
    summary: "3 buttons + 5b padding + signed 8b relative X/Y/Wheel (4 wire bytes)",
    hex: "05010902a1010901a1000509190129031500250195037501810295017505810305010930093109381581257f750895038106c0c0",
  },
  keyboard: {
    label: "Boot Keyboard",
    summary: "8 modifier bits + 6-key rollover array + 5 LED output bits",
    hex: "05010906a101050719e029e71500250175019508810295017508810195057501050819012905910295017503910195067508150025650507190029658100c0",
  },
  consumer: {
    label: "Consumer Control",
    summary: "Report ID 1 · 6 media transport bits (Vol+/-, Mute, Play/Pause, Next/Prev)",
    hex: "050c0901a1018501150025017501950609e909ea09e209cd09b509b68102750295018103c0",
  },
};

const HAT_DIRECTIONS: Array<{ id: HatDirection; label: string }> = [
  { id: "north", label: "N" },
  { id: "northEast", label: "NE" },
  { id: "east", label: "E" },
  { id: "southEast", label: "SE" },
  { id: "south", label: "S" },
  { id: "southWest", label: "SW" },
  { id: "west", label: "W" },
  { id: "northWest", label: "NW" },
  { id: "center", label: "Center" },
];

const GAMEPAD_BUTTONS = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

function bytesToHex(bytes: Uint8Array | number[]): string {
  return Array.from(bytes)
    .map((b) => b.toString(16).toUpperCase().padStart(2, "0"))
    .join(" ");
}

function formatHex16(v: number): string {
  return `0x${v.toString(16).toUpperCase().padStart(4, "0")}`;
}

function usagePageTone(page: number): BadgeTone {
  switch (page) {
    case 0x01:
      return "accent";
    case 0x02:
      return "warn";
    case 0x07:
    case 0x08:
      return "good";
    case 0x09:
      return "danger";
    default:
      return "neutral";
  }
}

function axisToPercent(v: number): number {
  return Math.max(0, Math.min(100, (v + 1) * 50));
}

function buildCodecInputs(
  desc: HidReportDescriptor,
  reportKind: ReportKind,
  reportId: number,
  profile: CodecProfile,
): FieldValueInput[] {
  if (profile === "zero") {
    return [];
  }
  const inputs: FieldValueInput[] = [];
  for (const field of desc.fields) {
    if (
      field.reportKind !== reportKind ||
      field.reportId !== reportId ||
      field.flags.isConstant ||
      field.bitSize === 0 ||
      field.bitSize > 64
    ) {
      continue;
    }
    const maxElems = Math.min(field.reportCount, 8);
    for (let elem = 0; elem < maxElems; elem++) {
      let value = 0;
      if (profile === "extreme") {
        value = elem % 2 === 0 ? field.logicalMaximum : field.logicalMinimum;
      } else if (!field.flags.isVariable) {
        // Array item (e.g. Boot Keyboard): emit Keyboard A (0x04) & Enter (0x28)
        if (elem === 0 && field.logicalMaximum >= 4) {
          value = 4;
        } else if (elem === 1 && field.logicalMaximum >= 40) {
          value = 40;
        }
      } else if (field.isSigned) {
        const halfNeg = Math.trunc(field.logicalMinimum / 2);
        const halfPos = Math.trunc(field.logicalMaximum / 2);
        value = elem % 2 === 0 ? halfNeg : halfPos;
      } else if (field.logicalMaximum <= 1) {
        value = elem % 2 === 0 ? 1 : 0;
      } else {
        const span = field.logicalMaximum - field.logicalMinimum;
        value = field.logicalMinimum + Math.trunc((span * ((elem % 3) + 1)) / 4);
      }

      if (value !== 0) {
        inputs.push({
          fieldIndex: field.index,
          elementIndex: elem,
          value,
        });
      }
    }
  }
  return inputs;
}

function DescriptorTreeTab(props: {
  activePreset: PresetId;
  hexInput: string;
  desc: HidReportDescriptor | null;
  error: string | null;
  onSelectPreset: (id: PresetId) => void;
  onHexChange: (hex: string) => void;
}) {
  const desc = props.desc;

  return (
    <View class="gap-4">
      <SectionCard
        title="USB HID 1.11 Descriptor Presets"
        subtitle={PRESETS[props.activePreset].summary}
        badge={desc ? `${desc.rawLength} B` : "Error"}
        badgeTone={desc ? "accent" : "danger"}
      >
        <View class="flex-row flex-wrap gap-2">
          {(Object.keys(PRESETS) as PresetId[]).map((id) => (
            <PillButton
              label={PRESETS[id].label}
              active={props.activePreset === id}
              tone="good"
              onPress={() => props.onSelectPreset(id)}
            />
          ))}
        </View>
        <Input
          testID="descriptor-hex-input"
          value={props.hexInput}
          placeholder="Paste raw USB HID Report Descriptor hex bytes..."
          onChange={({ value }) => props.onHexChange(value)}
          class="h-9 rounded-lg border border-border bg-background px-3 text-xs font-mono text-foreground"
        />
        {props.error ? (
          <View class="rounded-lg border border-rose-500/40 bg-rose-500/10 p-3">
            <Text class="text-xs text-rose-600">{props.error}</Text>
          </View>
        ) : null}
      </SectionCard>

      {desc ? (
        <View class="gap-4">
          <View class="flex-row flex-wrap gap-3">
            <View class="min-w-[260px] flex-1">
              <SectionCard
                title="Collection Hierarchy"
                subtitle={`Primary: ${Hid.usagePageName(desc.primaryUsagePage)} / ${Hid.usageName(desc.primaryUsagePage, desc.primaryUsage)}`}
                badge={`${desc.collections.length} nodes`}
                badgeTone="accent"
              >
                {desc.collections.length === 0 ? (
                  <EmptyState message="Descriptor defines no top-level collections." />
                ) : (
                  desc.collections.map((col) => (
                    <View
                      class="rounded-lg border border-border/60 bg-secondary/30 p-2.5 gap-1"
                      style={{ marginLeft: Math.min(col.depth, 4) * 14 }}
                    >
                      <View class="flex-row flex-wrap items-center justify-between gap-1.5">
                        <Text class="text-xs font-semibold text-foreground">
                          {`#${col.id} ${col.usageName}`}
                        </Text>
                        <View class="flex-row flex-wrap gap-1">
                          <Badge label={col.kind} tone="accent" />
                          <Badge label={col.usagePageName} tone={usagePageTone(col.usagePage)} />
                        </View>
                      </View>
                      <Text class="text-[11px] font-mono text-muted-foreground">
                        {`Usage ${formatHex16(col.usagePage)}:${formatHex16(col.usage)} · Depth ${col.depth} · ${col.fieldIndices.length} direct field(s)`}
                      </Text>
                    </View>
                  ))
                )}
              </SectionCard>
            </View>

            <View class="min-w-[260px] flex-1">
              <SectionCard
                title="Report Layouts"
                subtitle={`Report IDs: ${desc.usesReportIds ? "Yes" : "No"}`}
                badge={`${desc.layouts.length} layout(s)`}
                badgeTone={desc.usesReportIds ? "warn" : "good"}
              >
                {desc.layouts.length === 0 ? (
                  <EmptyState message="No Input, Output, or Feature report layouts declared." />
                ) : (
                  desc.layouts.map((layout) => (
                    <View class="rounded-lg border border-border/60 bg-secondary/30 p-2.5 gap-1">
                      <View class="flex-row items-center justify-between gap-2">
                        <Text class="text-xs font-semibold text-foreground">
                          {`${layout.reportKind.toUpperCase()} Report ID=${layout.reportId}`}
                        </Text>
                        <Badge
                          label={`${layout.wireByteLength} wire B`}
                          tone={layout.reportKind === "input" ? "good" : "accent"}
                        />
                      </View>
                      <Text class="text-[11px] font-mono text-muted-foreground">
                        {`${layout.bitLength} bits (${layout.byteLength} payload / ${layout.wireByteLength} wire bytes)`}
                      </Text>
                    </View>
                  ))
                )}
              </SectionCard>
            </View>
          </View>

          <SectionCard
            title={`Field Bit-Layout Map (${desc.fields.length})`}
            subtitle="Bit offsets exclude any leading Report ID wire byte"
            badge="HID 1.11"
          >
            {desc.fields.length === 0 ? (
              <EmptyState message="No Main item fields parsed." />
            ) : (
              desc.fields.map((field) => {
                const endBit = field.bitOffset + field.bitSize * field.reportCount;
                const modeLabel = field.flags.isConstant
                  ? "CONST"
                  : field.flags.isVariable
                    ? "VAR"
                    : "ARRAY";
                return (
                  <View class="rounded-lg border border-border/60 bg-secondary/30 p-2.5 gap-1">
                    <View class="flex-row flex-wrap items-center justify-between gap-1.5">
                      <Text class="text-xs font-mono font-semibold text-foreground">
                        {`#${field.index} [${field.reportKind.toUpperCase()} id=${field.reportId}] bits ${field.bitOffset}..${endBit}`}
                      </Text>
                      <View class="flex-row flex-wrap gap-1">
                        <Badge label={field.usagePageName} tone={usagePageTone(field.usagePage)} />
                        <Badge
                          label={modeLabel}
                          tone={field.flags.isConstant ? "neutral" : "good"}
                        />
                        {field.flags.isRelative ? <Badge label="REL" tone="warn" /> : null}
                        {field.flags.hasNullState ? <Badge label="NULL" tone="accent" /> : null}
                      </View>
                    </View>
                    <Text class="text-[11px] font-mono text-muted-foreground">
                      {`${field.reportCount}×${field.bitSize}b · ${field.isSigned ? "signed" : "unsigned"} range ${field.logicalMinimum}..${field.logicalMaximum}${field.physicalMaximum !== 0 || field.physicalMinimum !== 0 ? ` · phys ${field.physicalMinimum}..${field.physicalMaximum}` : ""}`}
                    </Text>
                  </View>
                );
              })
            )}
          </SectionCard>
        </View>
      ) : null}
    </View>
  );
}

function ReportCodecTab(props: {
  desc: HidReportDescriptor | null;
  profile: CodecProfile;
  onProfileChange: (p: CodecProfile) => void;
}) {
  const desc = props.desc;
  if (!desc || desc.layouts.length === 0) {
    return <EmptyState message="Parse a valid descriptor with at least one report layout to use Report Codec." />;
  }

  const targetLayout = desc.layouts.find((l) => l.reportKind === "input") ?? desc.layouts[0];
  let wireHex = "";
  let roundTripExact = false;
  let decoded: DecodedReport | null = null;
  let codecError: string | null = null;

  try {
    const inputs = buildCodecInputs(
      desc,
      targetLayout.reportKind,
      targetLayout.reportId,
      props.profile,
    );
    const wire = Hid.encodeReport(desc, targetLayout.reportKind, targetLayout.reportId, inputs);
    decoded = Hid.decodeReport(desc, targetLayout.reportKind, wire);
    const reencodedInputs: FieldValueInput[] = decoded.fields.map((f) => ({
      fieldIndex: f.fieldIndex,
      elementIndex: f.elementIndex,
      value: f.signedValue,
    }));
    const reencoded = Hid.encodeReport(
      desc,
      targetLayout.reportKind,
      targetLayout.reportId,
      reencodedInputs,
    );
    wireHex = bytesToHex(wire);
    roundTripExact = wireHex === bytesToHex(reencoded);
  } catch (err) {
    codecError = String(err);
  }

  return (
    <View class="gap-4">
      <SectionCard
        title="Bit-Exact Report Codec Round-Trip"
        subtitle={`Target: ${targetLayout.reportKind.toUpperCase()} Report ID=${targetLayout.reportId} (${targetLayout.wireByteLength} wire bytes)`}
        badge={roundTripExact ? "Round-Trip Exact" : "Codec Error"}
        badgeTone={roundTripExact ? "good" : "danger"}
      >
        <View class="flex-row flex-wrap gap-2">
          <PillButton
            label="Profile: Sample"
            active={props.profile === "sample"}
            onPress={() => props.onProfileChange("sample")}
          />
          <PillButton
            label="Profile: Extremes"
            active={props.profile === "extreme"}
            onPress={() => props.onProfileChange("extreme")}
          />
          <PillButton
            label="Profile: Zeroed"
            active={props.profile === "zero"}
            onPress={() => props.onProfileChange("zero")}
          />
        </View>

        {codecError ? (
          <EmptyState message={codecError} />
        ) : (
          <View class="rounded-lg border border-border bg-secondary/40 p-3 gap-1">
            <Text class="text-[11px] font-semibold text-muted-foreground">ENCODED WIRE BYTES (HEX)</Text>
            <Text class="text-xs font-mono font-semibold text-primary">{wireHex}</Text>
            <Text class="text-[11px] text-muted-foreground">
              {`Byte length: ${decoded?.byteLength ?? 0} · Decoded elements: ${decoded?.fields.length ?? 0}`}
            </Text>
          </View>
        )}
      </SectionCard>

      {decoded ? (
        <SectionCard
          title={`Decoded Field Elements (${decoded.fields.length})`}
          subtitle="Raw unsigned bits, two's complement signed integer, and normalized scalar"
          badge={`${decoded.reportKind.toUpperCase()} #${decoded.reportId}`}
          badgeTone="accent"
        >
          {decoded.fields.length === 0 ? (
            <EmptyState message="All bits in this layout are constant padding." />
          ) : (
            decoded.fields.slice(0, 24).map((f) => {
              const barPct = f.isSigned
                ? axisToPercent(f.normalized)
                : Math.max(0, Math.min(100, f.normalized * 100));
              return (
                <View class="rounded-lg border border-border/60 bg-secondary/30 p-2.5 gap-1.5">
                  <View class="flex-row flex-wrap items-center justify-between gap-1.5">
                    <Text class="text-xs font-semibold text-foreground">
                      {`${f.usageName} (field #${f.fieldIndex}[${f.elementIndex}])`}
                    </Text>
                    <View class="flex-row flex-wrap gap-1">
                      <Badge label={f.usagePageName} tone={usagePageTone(f.usagePage)} />
                      <Badge label={`bits ${f.bitOffset}..${f.bitOffset + f.bitSize}`} />
                      <Badge label={f.isSigned ? "SIGNED" : "UNSIGNED"} tone={f.isSigned ? "warn" : "neutral"} />
                    </View>
                  </View>
                  <MeterBar
                    percent={barPct}
                    tone={f.isSigned ? "accent" : "good"}
                    label={`raw=0x${f.rawUnsigned.toString(16).toUpperCase()} · signed=${f.signedValue}`}
                    valueLabel={`norm ${f.normalized.toFixed(3)}`}
                    height={5}
                  />
                </View>
              );
            })
          )}
        </SectionCard>
      ) : null}
    </View>
  );
}

function GamepadVisualizerTab(props: {
  simScenario: "active" | "drift";
  deadzoneMode: DeadzoneMode;
  wireHex: string;
  state: GamepadState;
  decodedCount: number;
  onToggleScenario: () => void;
  onToggleDeadzone: () => void;
}) {
  const s = props.state;
  const pressedSet = new Set(s.pressedButtons);

  return (
    <View class="gap-4">
      <SectionCard
        title="Dual-Stick Gamepad Studio"
        subtitle="Real-time encodeReport -> decodeGamepad pipeline with inner deadzone = 0.10"
        badge={`Report ID ${s.reportId}`}
        badgeTone="accent"
      >
        <View class="flex-row flex-wrap gap-2">
          <PillButton
            label={`Scenario: ${props.simScenario}`}
            active={props.simScenario === "active"}
            tone="good"
            onPress={props.onToggleScenario}
          />
          <PillButton
            label={`Deadzone: ${props.deadzoneMode}`}
            active={props.deadzoneMode === "radial"}
            tone="accent"
            onPress={props.onToggleDeadzone}
          />
        </View>
        <View class="rounded-lg border border-border bg-secondary/40 p-2.5 gap-1">
          <Text class="text-[11px] font-semibold text-muted-foreground">ENCODED INPUT REPORT (14 BYTES)</Text>
          <Text class="text-xs font-mono text-primary">{props.wireHex}</Text>
          <Text class="text-[11px] text-muted-foreground">
            {`Decoded fields: ${props.decodedCount} · Button mask: 0x${s.buttonsMaskLow.toString(16).toUpperCase().padStart(4, "0")}`}
          </Text>
        </View>
      </SectionCard>

      <View class="flex-row flex-wrap gap-3">
        <View class="min-w-[260px] flex-1">
          <SectionCard
            title="Left Analog Stick"
            subtitle={`Vector: (${s.leftX.toFixed(3)}, ${s.leftY.toFixed(3)})`}
            badge={s.leftX === 0 && s.leftY === 0 ? "Centered" : "Active"}
            badgeTone={s.leftX === 0 && s.leftY === 0 ? "neutral" : "good"}
          >
            <MeterBar
              percent={axisToPercent(s.leftX)}
              tone="accent"
              label="Left Stick X"
              valueLabel={s.leftX.toFixed(3)}
            />
            <MeterBar
              percent={axisToPercent(s.leftY)}
              tone="accent"
              label="Left Stick Y"
              valueLabel={s.leftY.toFixed(3)}
            />
            <Text class="text-xs font-mono text-foreground">
              {`Left Stick: (${s.leftX.toFixed(3)}, ${s.leftY.toFixed(3)})`}
            </Text>
          </SectionCard>
        </View>

        <View class="min-w-[260px] flex-1">
          <SectionCard
            title="Right Analog Stick"
            subtitle={`Vector: (${s.rightX.toFixed(3)}, ${s.rightY.toFixed(3)})`}
            badge={s.rightX === 0 && s.rightY === 0 ? "Zeroed (DZ)" : "Active"}
            badgeTone={s.rightX === 0 && s.rightY === 0 ? "warn" : "good"}
          >
            <MeterBar
              percent={axisToPercent(s.rightX)}
              tone="good"
              label="Right Stick X"
              valueLabel={s.rightX.toFixed(3)}
            />
            <MeterBar
              percent={axisToPercent(s.rightY)}
              tone="good"
              label="Right Stick Y"
              valueLabel={s.rightY.toFixed(3)}
            />
            <Text class="text-xs font-mono text-foreground">
              {`Right Stick: (${s.rightX.toFixed(3)}, ${s.rightY.toFixed(3)})`}
            </Text>
          </SectionCard>
        </View>
      </View>

      <View class="flex-row flex-wrap gap-3">
        <View class="min-w-[260px] flex-1">
          <SectionCard title="Analog Triggers (10-bit Unaligned)" badge="L2 / R2" badgeTone="warn">
            <MeterBar
              percent={s.leftTrigger * 100}
              tone={s.leftTrigger > 0.8 ? "danger" : "warn"}
              label="L2 Trigger (Brake)"
              valueLabel={`${(s.leftTrigger * 100).toFixed(1)}%`}
            />
            <MeterBar
              percent={s.rightTrigger * 100}
              tone={s.rightTrigger > 0.8 ? "danger" : "warn"}
              label="R2 Trigger (Accelerator)"
              valueLabel={`${(s.rightTrigger * 100).toFixed(1)}%`}
            />
            <Text class="text-xs font-mono text-muted-foreground">
              {`Triggers: L=${s.leftTrigger.toFixed(3)} R=${s.rightTrigger.toFixed(3)}`}
            </Text>
          </SectionCard>
        </View>

        <View class="min-w-[260px] flex-1">
          <SectionCard
            title="8-Way Hat Switch & Buttons"
            subtitle={`Hat: ${s.hatDirection} · Buttons: [${s.pressedButtons.join(", ")}]`}
            badge={`${s.pressedButtons.length} pressed`}
            badgeTone={s.pressedButtons.length > 0 ? "accent" : "neutral"}
          >
            <View class="flex-row flex-wrap gap-1.5">
              {HAT_DIRECTIONS.map((dir) => (
                <Badge
                  label={dir.label}
                  tone={s.hatDirection === dir.id ? "accent" : "neutral"}
                />
              ))}
            </View>
            <View class="flex-row flex-wrap gap-1.5 pt-1">
              {GAMEPAD_BUTTONS.map((btn) => (
                <Badge
                  label={`B${btn}`}
                  tone={pressedSet.has(btn) ? "good" : "neutral"}
                />
              ))}
            </View>
          </SectionCard>
        </View>
      </View>
    </View>
  );
}

function HostDevicesTab(props: {
  devices: HidDeviceInfo[];
  watcherRunning: boolean;
  watchStatus: string;
  events: HidHotplugEvent[];
  onScan: () => void;
  onToggleWatcher: () => void;
}) {
  return (
    <View class="gap-4">
      <SectionCard
        title="Host HID Enumeration & Hotplug Watcher"
        subtitle="Uses capabilities.application for live OS device discovery"
        badge={props.watcherRunning ? "Watcher Active" : "Watcher Idle"}
        badgeTone={props.watcherRunning ? "good" : "neutral"}
      >
        <View class="flex-row flex-wrap gap-2">
          <PillButton label="Rescan Host" active tone="accent" onPress={props.onScan} />
          <PillButton
            label="Toggle Hotplug Watcher"
            active={props.watcherRunning}
            tone="good"
            onPress={props.onToggleWatcher}
          />
        </View>
        <KeyValueRow label="Detected HID Devices" value={`${props.devices.length}`} />
        <KeyValueRow label="Watcher Status" value={props.watchStatus} />
        <KeyValueRow label="Observed Hotplug Events" value={`${props.events.length}`} />
      </SectionCard>

      <SectionCard
        title={`Connected HID Devices (${props.devices.length})`}
        badge={platform.os}
        badgeTone="accent"
      >
        {props.devices.length === 0 ? (
          <EmptyState message="No host HID devices visible (normal on headless CI runners)." />
        ) : (
          props.devices.map((dev) => (
            <View class="rounded-lg border border-border/60 bg-secondary/30 p-3 gap-1">
              <View class="flex-row flex-wrap items-center justify-between gap-2">
                <Text class="text-xs font-semibold text-foreground">{dev.name}</Text>
                <View class="flex-row flex-wrap gap-1">
                  <Badge label={dev.busType.toUpperCase()} tone="accent" />
                  <Badge label={`${formatHex16(dev.vendorId)}:${formatHex16(dev.productId)}`} />
                  {dev.usagePage !== 0 ? (
                    <Badge label={Hid.usagePageName(dev.usagePage)} tone={usagePageTone(dev.usagePage)} />
                  ) : null}
                </View>
              </View>
              <Text class="text-[11px] font-mono text-muted-foreground">
                {`${dev.path} · Usage ${formatHex16(dev.usagePage)}:${formatHex16(dev.usage)} · IF ${dev.interfaceNumber}${dev.manufacturer ? ` · ${dev.manufacturer}` : ""}`}
              </Text>
            </View>
          ))
        )}
      </SectionCard>
    </View>
  );
}

function App() {
  const activeTab = signal<TabId>("descriptor");
  const activePreset = signal<PresetId>("gamepad");
  const hexInput = signal<string>(PRESETS.gamepad.hex);
  const codecProfile = signal<CodecProfile>("sample");
  const deadzoneMode = signal<DeadzoneMode>("radial");
  const simScenario = signal<"drift" | "active">("active");
  const hostDevices = signal<HidDeviceInfo[]>([]);
  const watchStatus = signal<string>("Watcher idle");
  const watcherRunning = signal<boolean>(false);
  const hotplugEvents = signal<HidHotplugEvent[]>([]);

  let watcher: HidWatcher | null = null;

  const stopWatcher = () => {
    if (watcher) {
      watcher.stop();
      watcher = null;
      watcherRunning.set(false);
      watchStatus.set("Watcher stopped");
    }
  };

  const scanDevices = () => {
    try {
      const list = Hid.listDevices();
      hostDevices.set(list);
    } catch (err) {
      watchStatus.set(`Scan error: ${String(err)}`);
    }
  };

  const toggleWatcher = () => {
    if (watcher && watcher.isRunning) {
      stopWatcher();
      return;
    }
    watcher = HidWatcher.start({ pollIntervalMs: 250 });
    watcherRunning.set(watcher.isRunning);
    hostDevices.set(watcher.snapshot());
    const pending = watcher.pollEvents();
    if (pending.length > 0) {
      hotplugEvents.set([...hotplugEvents(), ...pending].slice(-20));
    }
    watchStatus.set(`Watcher active (${pending.length} pending events)`);
  };

  cleanup(stopWatcher);
  scanDevices();

  const isCompact = computed(() => windowSize().width < (platform.desktop ? 760 : 900));

  const parsedResult = computed<{ desc: HidReportDescriptor | null; error: string | null }>(() => {
    try {
      return { desc: Hid.parseDescriptorHex(hexInput()), error: null };
    } catch (err) {
      return { desc: null, error: String(err) };
    }
  });

  const gamepadDesc = Hid.parseDescriptorHex(PRESETS.gamepad.hex);

  const gamepadSim = computed<{
    wireHex: string;
    state: GamepadState;
    decoded: DecodedReport;
  }>(() => {
    const scenario = simScenario();
    const mode = deadzoneMode();

    const fieldValues =
      scenario === "active"
        ? [
            { usagePage: 0x01, usage: 0x30, value: -16384 },
            { usagePage: 0x01, usage: 0x31, value: 32767 },
            { usagePage: 0x01, usage: 0x33, value: 1500 },
            { usagePage: 0x01, usage: 0x34, value: -1000 },
            { usagePage: 0x02, usage: 0xc5, value: 512 },
            { usagePage: 0x02, usage: 0xc4, value: 1023 },
            { usagePage: 0x01, usage: 0x39, value: 1 },
            { usagePage: 0x09, usage: 1, value: 1 },
            { usagePage: 0x09, usage: 4, value: 1 },
          ]
        : [
            { usagePage: 0x01, usage: 0x30, value: 1200 },
            { usagePage: 0x01, usage: 0x31, value: -900 },
            { usagePage: 0x01, usage: 0x33, value: 0 },
            { usagePage: 0x01, usage: 0x34, value: 0 },
            { usagePage: 0x02, usage: 0xc5, value: 0 },
            { usagePage: 0x02, usage: 0xc4, value: 0 },
            { usagePage: 0x01, usage: 0x39, value: 8 },
          ];

    const wire = Hid.encodeReport(gamepadDesc, "input", 1, fieldValues);
    const decoded = Hid.decodeReport(gamepadDesc, "input", wire);
    const state = Hid.decodeGamepad(gamepadDesc, wire, {
      mode,
      innerDeadzone: 0.1,
      outerDeadzone: 0.0,
    });

    return {
      wireHex: bytesToHex(wire),
      state,
      decoded,
    };
  });

  const selectPreset = (preset: PresetId) => {
    activePreset.set(preset);
    hexInput.set(PRESETS[preset].hex);
  };

  const tabs = (): Array<{ id: TabId; label: string; count?: string }> => {
    const desc = parsedResult().desc;
    const devices = hostDevices();
    return [
      {
        id: "descriptor",
        label: "Descriptor Tree",
        count: desc ? `${desc.fields.length}F` : "!",
      },
      {
        id: "codec",
        label: "Report Codec",
        count: desc ? `${desc.layouts.length}L` : undefined,
      },
      {
        id: "gamepad",
        label: "Gamepad Visualizer",
        count: `${gamepadSim().state.pressedButtons.length}B`,
      },
      {
        id: "devices",
        label: "Host Devices & Hotplug",
        count: `${devices.length}`,
      },
    ];
  };

  const renderKpiStrip = () => {
    const desc = parsedResult().desc;
    const devices = hostDevices();
    const firstLayout = desc?.layouts.find((l) => l.reportKind === "input") ?? desc?.layouts[0];

    return (
      <View class="flex-row flex-wrap gap-3">
        <KpiCard
          title="Usage Page"
          value={desc ? Hid.usagePageName(desc.primaryUsagePage) : "Invalid"}
          subtitle={
            desc
              ? `Primary: ${Hid.usagePageName(desc.primaryUsagePage)} / ${Hid.usageName(desc.primaryUsagePage, desc.primaryUsage)}`
              : "Check descriptor hex bytes"
          }
          badge={desc ? formatHex16(desc.primaryUsagePage) : "ERR"}
          badgeTone={desc ? usagePageTone(desc.primaryUsagePage) : "danger"}
        />
        <KpiCard
          title="Collections"
          value={desc ? `${desc.collections.length}` : "0"}
          subtitle={desc ? `${desc.fields.length} Main item fields parsed` : "No hierarchy"}
          badge={desc ? `${desc.rawLength} B` : "0 B"}
          badgeTone="accent"
        />
        <KpiCard
          title="Report Size"
          value={firstLayout ? `${firstLayout.wireByteLength} B wire` : "N/A"}
          subtitle={
            firstLayout
              ? `${firstLayout.bitLength} bits · Report IDs: ${desc?.usesReportIds ? "Yes" : "No"}`
              : "No report layout"
          }
          badge={desc ? `${desc.layouts.length} layout` : "0"}
          badgeTone={desc?.usesReportIds ? "warn" : "good"}
        />
        <KpiCard
          title="Host Devices"
          value={`${devices.length}`}
          subtitle={watchStatus()}
          badge={watcherRunning() ? "Live" : "Idle"}
          badgeTone={watcherRunning() ? "good" : "neutral"}
        />
      </View>
    );
  };

  const renderTabContent = () => {
    const parsed = parsedResult();
    switch (activeTab()) {
      case "descriptor":
        return (
          <DescriptorTreeTab
            activePreset={activePreset()}
            hexInput={hexInput()}
            desc={parsed.desc}
            error={parsed.error}
            onSelectPreset={selectPreset}
            onHexChange={(v) => hexInput.set(v)}
          />
        );
      case "codec":
        return (
          <ReportCodecTab
            desc={parsed.desc}
            profile={codecProfile()}
            onProfileChange={(p) => codecProfile.set(p)}
          />
        );
      case "gamepad": {
        const sim = gamepadSim();
        return (
          <GamepadVisualizerTab
            simScenario={simScenario()}
            deadzoneMode={deadzoneMode()}
            wireHex={sim.wireHex}
            state={sim.state}
            decodedCount={sim.decoded.fields.length}
            onToggleScenario={() =>
              simScenario.set(simScenario() === "active" ? "drift" : "active")
            }
            onToggleDeadzone={() =>
              deadzoneMode.set(deadzoneMode() === "radial" ? "axial" : "radial")
            }
          />
        );
      }
      case "devices":
        return (
          <HostDevicesTab
            devices={hostDevices()}
            watcherRunning={watcherRunning()}
            watchStatus={watchStatus()}
            events={hotplugEvents()}
            onScan={scanDevices}
            onToggleWatcher={toggleWatcher}
          />
        );
    }
  };

  return (
    <View class="flex-1 bg-background">
      <View class="border-b border-border bg-card px-5 py-3.5 gap-1">
        <View class="flex-row flex-wrap items-center justify-between gap-2">
          <View class="gap-0.5 flex-1 min-w-[200px]">
            <Text class="text-lg font-semibold text-foreground">
              HID & Gamepad Studio
            </Text>
            <Text class="text-xs text-muted-foreground">
              {`USB HID 1.11 Engine · ${Hid.usagePageName(0x01)} / ${Hid.usageName(0x01, 0x05)} · ${Hid.usagePageName(0x0c)} / ${Hid.usageName(0x0c, 0xe9)}`}
            </Text>
          </View>
          <View class="flex-row flex-wrap items-center gap-1.5">
            <Badge label={`${platform.os}`} tone="accent" />
            <Badge label={watcherRunning() ? "Hotplug ON" : "Hotplug OFF"} tone={watcherRunning() ? "good" : "neutral"} />
          </View>
        </View>
      </View>

      {isCompact() ? (
        <View class="flex-1">
          <View class="border-b border-border bg-card/60 px-4 py-2">
            <View class="flex-row flex-wrap gap-1.5">
              {tabs().map((tab) => (
                <NavItem
                  label={tab.label}
                  count={tab.count}
                  active={activeTab() === tab.id}
                  compact
                  onPress={() => activeTab.set(tab.id)}
                />
              ))}
            </View>
          </View>
          <Scroll class="flex-1">
            <View class="p-4 gap-4 pb-[env(safe-area-inset-bottom)]">
              {renderKpiStrip()}
              {renderTabContent()}
            </View>
          </Scroll>
        </View>
      ) : (
        <View class="flex-1 flex-row">
          <View class="w-56 border-r border-border bg-card/50 p-3 gap-1.5">
            <Text class="px-2 pb-1 text-[11px] font-semibold text-muted-foreground">
              HID STUDIO
            </Text>
            {tabs().map((tab) => (
              <NavItem
                label={tab.label}
                count={tab.count}
                active={activeTab() === tab.id}
                compact={false}
                onPress={() => activeTab.set(tab.id)}
              />
            ))}
          </View>
          <Scroll class="flex-1">
            <View class="p-5 gap-4">
              {renderKpiStrip()}
              {renderTabContent()}
            </View>
          </Scroll>
        </View>
      )}
    </View>
  );
}

mount(() => (
  <Window id="main" title="nsh-hid Studio" width={1040} height={720}>
    {App}
  </Window>
));
