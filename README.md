<div align="center">
  <img src="docs/logo.png" alt="Logo de Ember" width="96" height="96">

  <h1>Ember</h1>
  <p><b>Optimiza y limpia Windows en milisegundos.</b><br>
  Un optimizador y debloater 100 % Rust: sin Electron, sin webview y sin PowerShell.</p>

  <p>
    <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-orange?logo=rust&logoColor=white">
    <img alt="Slint" src="https://img.shields.io/badge/UI-Slint-2379F4">
    <img alt="Windows" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?logo=windows&logoColor=white">
    <a href="../../releases/latest"><img alt="Versión" src="https://img.shields.io/github/v/release/JDULATE/ember?label=versi%C3%B3n&color=ff7a3d"></a>
    <a href="../../actions/workflows/ci.yml"><img alt="CI" src="https://github.com/JDULATE/ember/actions/workflows/ci.yml/badge.svg"></a>
    <a href="../../releases"><img alt="Descargas" src="https://img.shields.io/github/downloads/JDULATE/ember/total?label=descargas&color=3ecf8e"></a>
    <img alt="Licencia" src="https://img.shields.io/badge/licencia-GPL--3.0-blue">
  </p>

  <p>
    <a href="../../releases/latest"><b>⬇️ Descargar la última versión</b></a>
    &nbsp;·&nbsp;
    <a href="https://jdulate.github.io/ember/">Web</a>
    &nbsp;·&nbsp;
    <a href="#-preguntas-frecuentes">Preguntas frecuentes</a>
    &nbsp;·&nbsp;
    <a href="#-compilar">Compilar</a>
  </p>

  <br>
  <img src="docs/tweaks.png" alt="Ember: página de tweaks" width="90%">
</div>

<br>

> [!WARNING]
> Ember cambia la configuración de Windows. Cada tweak guarda una copia de lo que había y se puede revertir, y Ember crea un punto de restauración antes del primer cambio con riesgo de cada sesión. Aun así, lee la descripción de cada tweak antes de aplicarlo, sobre todo los marcados como **Peligroso**.

## ✨ Funciones

| Función | Qué hace |
| --- | --- |
| **Tweaks** | 52 tweaks en 9 categorías: registro, servicios, tareas programadas, plan de energía, apps de la Store, red, NVIDIA, Edge, OneDrive, telemetría, Copilot y más. Cada uno muestra si ya está aplicado, su riesgo y si necesita administrador. |
| **Copias exactas** | Antes de cada cambio guarda los valores que tenías: registro, tipo de inicio de cada servicio, plan de energía y apps instaladas. Revertir los restaura tal cual, no a los "valores por defecto". |
| **Perfiles** | «Mínimo», «Juegos» y «Privacidad» con un clic, después de ver la lista. Exporta lo que tienes aplicado e impórtalo en otro PC. **Revertir todo** lo deshace de una vez. |
| **Inicio de Windows** | Enciende y apaga los programas que arrancan con Windows, como el Administrador de tareas: no borra nada. |
| **Instalar programas** | 32 programas populares con winget, desde su fuente oficial y sin asistentes. |
| **Quitar apps** | Elimina las apps preinstaladas con la API de paquetes de Windows, para todos los usuarios y los nuevos. Al revertir reinstala desde la Store solo las que tenías. |
| **Limpieza** | Temporales, papelera, caché de Windows Update, shaders de DirectX, miniaturas, volcados y Prefetch, con el tamaño de cada categoría. Analiza 84.000 archivos en ~1,3 s. |
| **DNS** | Cloudflare, Google, Quad9, OpenDNS y AdGuard en IPv4 e IPv6, con una medición de latencia real para elegir el más rápido. Guarda tu DNS anterior para volver a él. |
| **Sistema** | Windows, procesador, memoria, gráfica, disco y tiempo encendido. Puntos de restauración con un clic. |
| **Línea de comandos** | `ember-cli` hace todo lo anterior desde la terminal, para usarlo en scripts. |

<div align="center">
  <img src="docs/limpieza.png" alt="Ember: limpieza" width="45%">
  &nbsp;
  <img src="docs/dns.png" alt="Ember: DNS" width="45%">
  <br><br>
  <img src="docs/perfiles.png" alt="Ember: perfiles" width="45%">
  &nbsp;
  <img src="docs/instalar.png" alt="Ember: instalar programas" width="45%">
</div>

## ⚡ Por qué Ember

Ember nació como reescritura de [Sparkle](https://github.com/thedogecraft/sparkle). Hace lo mismo, pero en Rust nativo:

| | Sparkle (Electron) | Ember (Rust) |
| --- | --- | --- |
| Descarga | > 100 MB instalado | ~7 MB en zip, un `.exe` portable |
| Ventana visible | 1-3 s | **~0,4 s** |
| RAM | 150-300 MB | **~9 MB** |
| Aplicar un tweak de registro | 300-800 ms (arranca PowerShell) | **< 1 ms** (API de Windows directa) |
| Comprobar el estado de los 52 tweaks | un PowerShell por tweak | **~280 ms** en total (~80 ms sin NVIDIA) |

Medido con la versión release en un Ryzen 5 4500 con Windows 11.

La lentitud de este tipo de herramientas no viene solo de Electron: viene de lanzar `powershell.exe` para cada cambio. Ember habla directamente con Windows (registro, Service Control Manager, `powrprof`, `PackageManager`, `iphlpapi`), así que un tweak se aplica en lo que tarda una llamada al sistema.

### Más prudente donde importa

- **Edge** se desinstala sin borrar tu perfil, así que favoritos y contraseñas siguen en el disco.
- **OneDrive** no se desinstala si tu Escritorio o tus Documentos están dentro de OneDrive, para no dejarte sin acceso a archivos que solo están en la nube.
- **El debloat** no quita Teams, que es el mismo paquete que el cliente del trabajo, ni Vincular teléfono.
- **Los comandos del sistema** comprueban primero si el cambio ya estaba hecho. Así, revertir no te enciende la hibernación si ya la tenías apagada.
- **El punto de restauración** quita el límite de uno al día solo mientras lo crea. Ember no tiene ningún botón que borre todas tus copias de sombra.
- **Solo puede ejecutar cuatro programas** (`bcdedit`, `netsh`, `powercfg` y `winget`). El catálogo rechaza cualquier otro.

## 🚀 Empezar

1. Descarga `ember-…-windows-x64.zip` desde [Releases](../../releases/latest).
2. Descomprímelo donde quieras. No hace falta instalar nada.
3. Ejecuta `ember.exe`. Pide permisos de administrador, que hacen falta para la mayoría de los tweaks.

Para la terminal:

```powershell
ember-cli list                      # todos los tweaks y su estado
ember-cli apply disable-telemetry   # aplicar uno
ember-cli revert disable-telemetry  # y deshacerlo
ember-cli clean scan                # cuánto se puede limpiar
ember-cli dns bench                 # latencia de cada DNS
ember-cli info                      # datos del equipo
ember-cli restore-point             # crear un punto de restauración
ember-cli profile apply juegos      # aplicar un perfil (o un archivo .json)
ember-cli profile export mio.json   # guardar lo aplicado en un perfil
ember-cli revert-all                # deshacer todo lo que aplicó Ember
ember-cli startup list              # programas que arrancan con Windows
ember-cli startup disable Steam     # que no arranque (enable para volver)
ember-cli install Mozilla.Firefox   # instalar un programa de la lista
```

## ❓ Preguntas frecuentes

<details>
<summary><b>¿Es seguro?</b></summary>

Ember es código abierto con licencia GPL-3.0: puedes leer cada tweak en [`tweaks/`](tweaks) y compilarlo tú mismo. Cada cambio guarda una copia exacta de lo que había. Si una escritura falla a medias, Ember deshace lo ya escrito. Los tweaks con riesgo piden confirmación y van precedidos de un punto de restauración.
</details>

<details>
<summary><b>¿Puedo deshacer lo que hace?</b></summary>

Sí. Pulsa **Revertir** en cualquier tweak aplicado y vuelven tus valores anteriores, no unos valores genéricos. Para las apps quitadas, Ember reinstala desde la Store las que tenías. Y siempre queda el punto de restauración del sistema.
</details>

<details>
<summary><b>¿Mejora el rendimiento?</b></summary>

Depende del equipo y de lo que apliques. Ember quita procesos, servicios y tareas en segundo plano que no necesitas, para que el PC dedique sus recursos a lo que importa. Ningún tweak es inventado: todos vienen de Sparkle, de WinUtil de Chris Titus Tech o de la documentación de Microsoft.
</details>

<details>
<summary><b>¿Por qué pide permisos de administrador?</b></summary>

Los servicios, las directivas del sistema, las apps de todos los usuarios, el DNS y los puntos de restauración solo los puede cambiar un administrador. Los tweaks que solo tocan tu usuario funcionan sin permisos con <code>ember-cli</code>.
</details>

<details>
<summary><b>Windows SmartScreen dice que es peligroso</b></summary>

El ejecutable no está firmado, porque un certificado cuesta cientos de euros al año. Windows avisa de cualquier `.exe` sin firma que no conoce. Pulsa **Más información** y después **Ejecutar de todas formas**. Si prefieres no fiarte, [compílalo tú](#-compilar).
</details>

<details>
<summary><b>¿Qué no incluye respecto a Sparkle?</b></summary>

- **Desactivar Defender en tiempo real:** la protección contra alteraciones lo bloquea y Windows lo reactiva solo.
- **Desactivar BitLocker:** descifra todo el disco durante horas y no se puede deshacer.
</details>

## 🧩 Añadir un tweak

Cada tweak es un archivo `tweaks/<id>.toml` que se incrusta en el ejecutable al compilar:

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
value = { string = "0" }      # dword | qword | string | expand_string | binary = [..]
revert = { string = "400" }   # valor de Windows si no hay copia de seguridad
# on_revert = "delete-key"    # o borrar la clave entera al revertir
# on_revert = "delete-value"  # o borrar el valor (Windows lo lee como su valor por defecto)
# Un * en la ruta cubre cada subclave, como un adaptador de red: ...\Tcpip\Parameters\Interfaces\*
```

También puede cambiar servicios, activar un plan de energía, quitar apps, ejecutar un programa del sistema o una acción especial:

```toml
services = [
    # automatic | automatic-delayed | manual | disabled; "*" final para servicios por usuario
    { name = "DiagTrack", startup = "disabled", revert = "automatic" },
]
power_plan = "ultimate"

apps = [
    # "*" al principio o al final para prefijos y sufijos (editores como 4DF9E0F8.Netflix)
    { package = "Microsoft.BingNews", store_id = "9WZDNCRFHVFW" },  # store_id: para reinstalar
]

[[run]]   # solo bcdedit, netsh, powercfg o winget
apply = ["powercfg", "/hibernate", "off"]
revert = ["powercfg", "/hibernate", "on"]
# Si ya se cumple, no se ejecuta y revertir no lo deshace:
check = { path = 'HKLM\SYSTEM\CurrentControlSet\Control\Power', name = "HibernateEnabled", value = { dword = 0 } }

# Tareas programadas que se desactivan; revertir enciende solo las que estaban encendidas
tasks = [{ path = '\Microsoft\Windows\Autochk\Proxy' }]

action = "remove-edge"   # remove-edge | remove-onedrive | pwsh-default | nvidia-max-performance | nvidia-low-latency
```

`cargo test` comprueba que cada definición se lee bien y que todo cambio tiene forma de revertirse.

## 🛠 Compilar

Necesitas **Windows 10/11**, **Rust estable** (edición 2024) y el **Windows SDK**, que trae `rc.exe` para el icono.

```sh
git clone https://github.com/JDULATE/ember.git
cd ember
cargo run -p ember                    # depuración, sin pedir administrador
cargo build --release -p ember        # target/release/ember.exe, pide administrador al abrir
cargo test --workspace
```

| Ruta | Qué es |
| --- | --- |
| `crates/ember-core` | Motor nativo: registro, servicios, energía, apps, programas, copias de seguridad, limpieza, DNS e información del sistema |
| `crates/ember` | App de escritorio con [Slint](https://slint.dev), renderizada por software para arrancar al instante |
| `crates/ember-cli` | La línea de comandos |
| `tweaks/*.toml` | Las definiciones de los tweaks |

Para publicar una versión basta con subir una etiqueta `vX.Y.Z`: el workflow `release.yml` ejecuta las pruebas, compila y publica el zip con su SHA-256.

## 🗺 Hoja de ruta

- [x] Tweaks de registro nativos con copia exacta
- [x] Servicios, plan de energía, DNS y limpieza
- [x] Apps de la Store, Edge, OneDrive y el resto de tweaks de Sparkle
- [x] Punto de restauración, página Sistema y releases automáticas
- [x] Página de programas de inicio de Windows
- [x] Perfiles de un clic ("Juegos", "Privacidad", "Mínimo"), exportables
- [x] "Revertir todo"
- [x] Instalador de programas con winget
- [x] Más tweaks: anuncios del menú Inicio, tareas de telemetría, drivers de Windows Update, latencia para juegos, NVIDIA
- [ ] Ejecutable firmado
- [ ] Actualizaciones automáticas

## 🤝 Contribuir

Los informes de fallos y las ideas son bienvenidos en [Issues](../../issues). Para un tweak nuevo basta con un archivo TOML en [`tweaks/`](tweaks) (mira [Añadir un tweak](#-añadir-un-tweak)) con:

- de dónde sale el cambio (documentación de Microsoft u otro proyecto);
- cómo se revierte;
- `cargo test` en verde.

## 💖 Créditos

- [**Sparkle**](https://github.com/thedogecraft/sparkle), el proyecto en el que se basa Ember y del que vienen la mayoría de los tweaks.
- [**WinUtil de Chris Titus Tech**](https://github.com/ChrisTitusTech/winutil): varios tweaks, a través de Sparkle.
- [**Win11Debloat de Raphire**](https://github.com/Raphire/Win11Debloat): la lista de apps del debloat.

Más detalles en [NOTICE](NOTICE).

## 📄 Licencia

[GPL-3.0-only](LICENSE), la misma que Sparkle.

<p align="center"><sub>Hecho en Rust 🦀 con una pequeña llama 🔥</sub></p>
