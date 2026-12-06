# Shared derivation for the flake and a future Nixpkgs package.
# For Nixpkgs, pass a fixed-output `src` (normally fetchFromGitHub) and its version.
{ lib
, rustPlatform
, pkg-config
, dbus
, src
, version
}:
rustPlatform.buildRustPackage {
  pname = "bluekey";
  inherit src version;

  cargoHash = "sha256-hg6Mj+3E7lHvfXYMVPfNxDoATsg/M3VxVa2EGckOCRY=";

  nativeBuildInputs = [ pkg-config ];
  buildInputs = [ dbus ];

  postInstall = ''
    install -Dm644 "${src}/bluekey/install/bluekeyd.service" \
      "$out/lib/systemd/system/bluekeyd.service"
    substituteInPlace "$out/lib/systemd/system/bluekeyd.service" \
      --replace-fail "/usr/local/bin/bluekeyd" "$out/bin/bluekeyd"

    install -Dm644 "${src}/bluekey/install/us.colbystuff.Bluekey.conf" \
      "$out/share/dbus-1/system.d/us.colbystuff.Bluekey.conf"

    install -Dm644 "${src}/bluekey/install/us.colbystuff.Bluekey.service" \
      "$out/share/dbus-1/system-services/us.colbystuff.Bluekey.service"
    substituteInPlace "$out/share/dbus-1/system-services/us.colbystuff.Bluekey.service" \
      --replace-fail "/usr/local/bin/bluekeyd" "$out/bin/bluekeyd" \
      --replace-fail "SystemdService=bluekey.service" "SystemdService=bluekeyd.service"
  '';

  meta = with lib; {
    description = "Pass a keyboard or mouse through an emulated Bluetooth device";
    homepage = "https://github.com/olbyolby/bluekey";
    license = licenses.gpl3Only;
    platforms = platforms.linux;
    mainProgram = "bluekey";
  };
}
