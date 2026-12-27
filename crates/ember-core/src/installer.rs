//! A short list of popular programs to install with winget.

/// A program in the installer, by its winget id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Program {
    pub id: &'static str,
    pub name: &'static str,
    pub group: &'static str,
}

const fn p(group: &'static str, name: &'static str, id: &'static str) -> Program {
    Program { id, name, group }
}

/// Every id was checked with `winget show --exact --source winget`.
pub const PROGRAMS: &[Program] = &[
    p("Navegadores", "Firefox", "Mozilla.Firefox"),
    p("Navegadores", "Google Chrome", "Google.Chrome"),
    p("Navegadores", "Brave", "Brave.Brave"),
    p("Navegadores", "Opera GX", "Opera.OperaGX"),
    p("Comunicación", "Discord", "Discord.Discord"),
    p("Comunicación", "Telegram", "Telegram.TelegramDesktop"),
    p("Comunicación", "Zoom", "Zoom.Zoom"),
    p("Juegos", "Steam", "Valve.Steam"),
    p("Juegos", "Epic Games", "EpicGames.EpicGamesLauncher"),
    p("Juegos", "EA app", "ElectronicArts.EADesktop"),
    p("Juegos", "Ubisoft Connect", "Ubisoft.Connect"),
    p("Juegos", "GOG Galaxy", "GOG.Galaxy"),
    p("Multimedia", "VLC", "VideoLAN.VLC"),
    p("Multimedia", "Spotify", "Spotify.Spotify"),
    p("Multimedia", "OBS Studio", "OBSProject.OBSStudio"),
    p("Multimedia", "Audacity", "Audacity.Audacity"),
    p("Multimedia", "GIMP", "GIMP.GIMP.3"),
    p("Utilidades", "7-Zip", "7zip.7zip"),
    p("Utilidades", "Notepad++", "Notepad++.Notepad++"),
    p("Utilidades", "PowerToys", "Microsoft.PowerToys"),
    p("Utilidades", "Everything", "voidtools.Everything"),
    p("Utilidades", "ShareX", "ShareX.ShareX"),
    p("Utilidades", "qBittorrent", "qBittorrent.qBittorrent"),
    p("Hardware", "CPU-Z", "CPUID.CPU-Z"),
    p("Hardware", "GPU-Z", "TechPowerUp.GPU-Z"),
    p("Hardware", "HWiNFO", "REALiX.HWiNFO"),
    p("Hardware", "CrystalDiskInfo", "CrystalDewWorld.CrystalDiskInfo"),
    p("Desarrollo", "Visual Studio Code", "Microsoft.VisualStudioCode"),
    p("Desarrollo", "Git", "Git.Git"),
    p("Desarrollo", "Python 3.13", "Python.Python.3.13"),
    p("Desarrollo", "Node.js LTS", "OpenJS.NodeJS.LTS"),
    p("Desarrollo", "Windows Terminal", "Microsoft.WindowsTerminal"),
];

/// Installs a program from the list, as the normal user.
pub fn install(program: &Program) -> Result<(), crate::Error> {
    crate::apps::winget_install(program.id, "winget")
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = super::PROGRAMS.iter().map(|p| p.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), super::PROGRAMS.len());
    }
}
