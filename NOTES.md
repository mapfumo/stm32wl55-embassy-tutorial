# Hardware Reference & Troubleshooting

Quick reference for NUCLEO-WL55JC1 pin mappings and common build errors.

## NUCLEO-WL55JC1 Pin Mapping

### LEDs (Active-High)

Active-high means: set pin HIGH to turn LED ON, LOW to turn OFF.

| LED  | Color | Pin  | Schematic Name |
|------|-------|------|----------------|
| LED1 | Blue  | PB15 | LD1            |
| LED2 | Green | PB9  | LD2            |
| LED3 | Red   | PB11 | LD3            |

### Buttons

The STM32WL55 is a dual-core MCU. Each button is routed to a specific core by default.

| Button | Pin  | Default Core | Pull    | Active |
|--------|------|--------------|---------|--------|
| B1     | PA0  | Cortex-M0+   | Pull-up | Low    |
| B2     | PA1  | Cortex-M4    | Pull-up | Low    |
| B3     | PC6  | Cortex-M0+   | Pull-up | Low    |
| Reset  | NRST | Both         | -       | Low    |

> **Note**: This project targets the Cortex-M4 core, so only B2 (PA1) is usable.

### USART2 (Virtual COM Port)

Connected to ST-Link for USB serial. Shows up as a COM port on your PC.

| Signal | Pin | Direction |
|--------|-----|-----------|
| TX     | PA2 | MCU → PC  |
| RX     | PA3 | PC → MCU  |

Settings: 115200 baud, 8N1

## Troubleshooting

### Linker Errors

| Error | Cause | Fix |
|-------|-------|-----|
| `cannot find linker script defmt.x` | `-Tdefmt.x` in rustflags but no defmt crates | Add `defmt`, `defmt-rtt`, `panic-probe` to Cargo.toml, OR remove `-Tdefmt.x` from `.cargo/config.toml` |
| `region 'FLASH' already defined` | Two memory scripts: `-Tmemory.x` AND `embassy-stm32` `memory-x` feature | Remove `-Tmemory.x` from `.cargo/config.toml`; the `memory-x` feature provides it |
| `undefined symbol: _critical_section_*` | Missing critical section implementation | Add `critical-section-single-core` feature to `cortex-m` in Cargo.toml |

### Defmt / RTT Logging

| Error | Cause | Fix |
|-------|-------|-----|
| `<invalid location: defmt frame-index>` | defmt crate version doesn't match probe-rs decoder | Pin `defmt = "=0.3.5"` to match probe-rs 0.30.x |
| `WARN ... Insufficient DWARF info` | Release profile strips debug info | Add `[profile.release] debug = 2` to Cargo.toml |
| No RTT output at all | probe-rs not finding RTT control block | Ensure `defmt-rtt` is in dependencies and linked (`use defmt_rtt as _;`) |

### Embassy / HAL

| Error | Cause | Fix |
|-------|-------|-----|
| `embassy` crate not found | `embassy` is a placeholder, not a real crate | Use specific crates: `embassy-executor`, `embassy-stm32`, `embassy-time`, `embassy-sync` |
| `NoDma` doesn't implement `RxDma/TxDma` | Async UART requires DMA channels | Pass DMA channels to `Uart::new()`: e.g., `p.DMA1_CH1`, `p.DMA1_CH2` |
| Compile errors in `rtc`/`low_power` | STM32WL support incomplete in embassy-stm32 v0.1.0 | Don't use `low-power` feature; wait for upstream fix |

## Memory Map (STM32WL55JC)

From `memory.x`:

| Region | Start      | Size  | Notes |
|--------|------------|-------|-------|
| FLASH  | 0x08000000 | 256KB | Program storage |
| RAM    | 0x20000000 | 64KB  | RAM1 (32KB) + RAM2 (32KB) |

Stack starts at top of RAM and grows downward.

## Useful Commands

```bash
# Build release
cargo build --release

# Flash and run with RTT logging
probe-rs run --chip STM32WL55JCIx target/thumbv7em-none-eabihf/release/o1-embassy

# Just flash (no RTT)
probe-rs download --chip STM32WL55JCIx target/thumbv7em-none-eabihf/release/o1-embassy

# Check connected probes
probe-rs list

# Erase chip
probe-rs erase --chip STM32WL55JCIx
```
