# Ember

Optimizador y debloater de Windows escrito 100 % en Rust: sin Electron, sin webview y, en los tweaks nativos, sin PowerShell.

Ember es una reescritura inspirada en [Sparkle](https://github.com/thedogecraft/sparkle) (GPL-3.0). Los tweaks parten del trabajo de ese proyecto; ver [NOTICE](NOTICE).

## Por qué

| | Sparkle (Electron) | Ember (Rust) |
|---|---|---|
| Ejecutable | > 100 MB instalado | 12 MB, un solo `.exe` |
| Ventana visible | 1-3 s | ~0,4 s |
| RAM privada | 150-300 MB | ~9 MB |
| Aplicar un tweak de registro | 300-800 ms (arranca `powershell.exe`) | microsegundos (API Win32 directa) |

Las cifras de Ember son de una compilación de depuración en un equipo de prueba; la de release es más rápida.

## Qué hace hoy

- 24 tweaks aplicados con la API de Windows, sin PowerShell: 22 de registro, unos 280 servicios en inicio manual (Service Control Manager) y el plan Máximo rendimiento (`powrprof`).
- Antes de aplicar guarda los valores exactos que tenías: valores del registro, tipo de inicio de cada servicio y plan de energía activo (en `%LOCALAPPDATA%\Ember\backups`), y al revertir los restaura, borrando también las claves que el tweak creó.
- Si una escritura falla a medias, deshace lo ya escrito.
- Detecta qué tweaks ya están aplicados leyendo el registro.
- Los tweaks de riesgo piden confirmación; los que tocan HKLM requieren administrador.
- **Limpieza**: temporales, papelera, caché de Windows Update, shaders de DirectX, miniaturas, volcados y Prefetch. Analiza 84.000 archivos en ~1,3 s. Nunca sigue enlaces ni junctions, no borra archivos en uso ni temporales de la última hora, y se niega a vaciar carpetas como `C:\` o el perfil de usuario aunque `TEMP` apunte ahí.
- **DNS**: Cloudflare, Google, Quad9, OpenDNS y AdGuard con `SetInterfaceDnsSettings`, IPv4 e IPv6. Mide la latencia real de cada proveedor con consultas UDP propias y guarda tu configuración anterior para restaurarla. Solo toca adaptadores con puerta de enlace, así que VPN como Tailscale conservan su DNS.

## Estructura

| Ruta | Qué es |
|---|---|
| `crates/ember-core` | Modelo de tweaks, motor de registro nativo, copias de seguridad |
| `crates/ember` | App de escritorio con [Slint](https://slint.dev) (renderizado por software) |
| `crates/ember-cli` | `ember-cli list \| status \| apply \| revert`, `clean [scan]`, `dns [list \| bench \| set]` |
| `tweaks/*.toml` | Definiciones de tweaks, incrustadas en el ejecutable al compilar |

## Compilar

```sh
cargo build --release -p ember        # target/release/ember.exe (pide admin al abrir)
cargo run -p ember                    # depuración, sin pedir admin
cargo test --workspace
```

## Añadir un tweak

Crea `tweaks/<id>.toml`:

```toml
id = "menu-show-delay-zero"
title = "Menús sin retraso"
description = "Los submenús se abren al instante en lugar de esperar 400 ms."
category = ["Performance", "Appearance"]
risk = "safe"                 # safe | caution | danger
restart_explorer = false
reboot_required = false

[[registry]]
path = 'HKCU\Control Panel\Desktop'
name = "MenuShowDelay"        # "" es el valor predeterminado de la clave
value = { string = "0" }      # dword | qword | string | expand_string
revert = { string = "400" }   # valor de Windows si no hay copia de seguridad
# on_revert = "delete-key"    # o borrar la clave entera al revertir
```

Un tweak también puede cambiar servicios o activar un plan de energía:

```toml
services = [
    # automatic | automatic-delayed | manual | disabled; "*" final para servicios por usuario
    { name = "DiagTrack", startup = "disabled", revert = "automatic" },
    { name = "CDPUserSvc_*", startup = "manual", revert = "automatic" },
]
power_plan = "ultimate"
```

## Hoja de ruta

1. ~~Tweaks de registro nativos con copia de seguridad~~ (fase 1)
2. ~~Servicios y plan de energía en nativo~~ (fase 2a); ~~DNS y limpiador~~ (fase 2b)
3. Tweaks complejos (Edge, OneDrive, apps Appx, telemetría): primero con PowerShell aislado y después en nativo
4. Punto de restauración del sistema antes de aplicar, instalador y actualizaciones

## Licencia

GPL-3.0-only. Ver [LICENSE](LICENSE).
