# Ember

Optimizador y debloater de Windows escrito 100 % en Rust: sin Electron, sin webview y, en los tweaks nativos, sin PowerShell.

Ember es una reescritura inspirada en [Sparkle](https://github.com/thedogecraft/sparkle) (GPL-3.0). Los tweaks parten del trabajo de ese proyecto; ver [NOTICE](NOTICE).

## Por qué

| | Sparkle (Electron) | Ember (Rust) |
|---|---|---|
| Ejecutable | > 100 MB instalado | ~12 MB, un solo `.exe` portable |
| Ventana visible | 1-3 s | ~0,4 s |
| RAM privada | 150-300 MB | ~9 MB |
| Aplicar un tweak de registro | 300-800 ms (arranca `powershell.exe`) | microsegundos (API Win32 directa) |

Cifras de Ember medidas con la compilación de release en un Ryzen 5 4500 con Windows 11.

## Qué hace

- **41 tweaks**, todos sin PowerShell:
  - registro, con la API Win32;
  - unos 250 servicios en inicio manual, con el Service Control Manager;
  - el plan Máximo rendimiento, con `powrprof`;
  - apps de la Store, con `PackageManager`;
  - ajustes que solo exponen `bcdedit`, `netsh` y `powercfg`;
  - Edge, OneDrive y el perfil por defecto de Windows Terminal.
- **Copia exacta antes de cada cambio**, en `%LOCALAPPDATA%\Ember\backups`: valores del registro, tipo de inicio de cada servicio, plan de energía y apps que había instaladas. Al revertir lo restaura, borra las claves que el tweak creó y reinstala con winget solo las apps que tenías.
- **Si una escritura falla a medias**, deshace lo ya escrito. Lo que Windows protege (algunos servicios y apps) se avisa sin parar el resto.
- **Punto de restauración del sistema** antes del primer tweak con riesgo de cada sesión, y bajo demanda desde la página Sistema.
- Detecta qué tweaks ya están aplicados. Los de riesgo piden confirmación.
- **Limpieza**: temporales, papelera, caché de Windows Update, shaders de DirectX, miniaturas, volcados y Prefetch. Analiza 84.000 archivos en ~1,3 s. Nunca sigue enlaces ni junctions, no borra archivos en uso ni temporales de la última hora, y se niega a vaciar carpetas como `C:\` o el perfil de usuario aunque `TEMP` apunte ahí.
- **DNS**: Cloudflare, Google, Quad9, OpenDNS y AdGuard con `SetInterfaceDnsSettings`, en IPv4 e IPv6. Mide la latencia real de cada proveedor con consultas UDP propias y guarda tu configuración anterior para restaurarla. Solo toca adaptadores con puerta de enlace, así que VPN como Tailscale conservan su DNS.
- **Sistema**: Windows, procesador, memoria, gráfica, disco y tiempo encendido.

### Diferencias con Sparkle

- Edge se desinstala sin borrar tu perfil (favoritos, contraseñas).
- OneDrive no se desinstala si tus carpetas de Escritorio o Documentos están en OneDrive. Sparkle las movía con `robocopy /mov`.
- El debloat no quita Teams ni Vincular teléfono.
- El punto de restauración quita el límite de uno al día solo mientras se crea. No hay botón para borrar todas las copias de sombra.
- Se corrigen dos fallos: el servicio de informe de errores (`WerSvc`, no `wermgr`) y un valor de registro que se escribía roto.
- **No incluidos:**
  - desactivar Defender en tiempo real, porque la protección contra alteraciones lo impide y Windows lo reactiva;
  - desactivar BitLocker, que descifra el disco durante horas y no se puede deshacer;
  - los ajustes de NVIDIA, que necesitan su API propietaria.

## Estructura

| Ruta | Qué es |
|---|---|
| `crates/ember-core` | Modelo de tweaks, motor nativo (registro, servicios, energía, apps, programas), copias de seguridad, limpieza, DNS e información del sistema |
| `crates/ember` | App de escritorio con [Slint](https://slint.dev) (renderizado por software) |
| `crates/ember-cli` | `ember-cli list \| status \| apply \| revert`, `clean [scan]`, `dns [list \| bench \| set]`, `info`, `restore-point` |
| `tweaks/*.toml` | Definiciones de tweaks, incrustadas en el ejecutable al compilar |

## Descargar

Cada versión publica en [Releases](../../releases) un zip portable con `ember.exe` y `ember-cli.exe`. Para publicar una versión nueva basta con subir una etiqueta `vX.Y.Z`: el workflow `release.yml` compila, prueba y la publica.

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
# on_revert = "delete-value"  # o borrar el valor (Windows lo lee como su valor por defecto)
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

Quitar apps de la Store, ejecutar un programa del sistema o una acción especial:

```toml
apps = [
    # "*" al principio o al final para prefijos y sufijos (editores como 4DF9E0F8.Netflix)
    { package = "Microsoft.BingNews", store_id = "9WZDNCRFHVFW" },  # store_id: para reinstalar
]

[[run]]   # solo bcdedit, netsh, powercfg o winget
apply = ["powercfg", "/hibernate", "off"]
revert = ["powercfg", "/hibernate", "on"]

action = "remove-edge"   # remove-edge | remove-onedrive | pwsh-default
```

## Hoja de ruta

1. ~~Tweaks de registro nativos con copia de seguridad~~ (fase 1)
2. ~~Servicios y plan de energía~~ (fase 2a); ~~DNS y limpieza~~ (fase 2b)
3. ~~Apps de la Store, programas del sistema, Edge, OneDrive y el resto de tweaks~~ (fase 3)
4. ~~Punto de restauración, página Sistema e icono en el ejecutable~~ (fase 4)
5. Ideas: perfiles exportables, tweaks por línea de comandos en lote, actualizaciones automáticas.

## Licencia

GPL-3.0-only. Ver [LICENSE](LICENSE).
