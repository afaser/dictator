{ pkgs, buildInputs, runtimeDependencies }:
{ version, src }:
pkgs.stdenv.mkDerivation {
  pname = "dictator";
  inherit version src;
  sourceRoot = ".";

  nativeBuildInputs = [
    pkgs.autoPatchelfHook
    pkgs.patchelf
  ];

  inherit buildInputs runtimeDependencies;

  dontConfigure = true;
  dontBuild = true;

  installPhase = ''
    runHook preInstall
    mkdir -p $out/bin
    install -m755 dictator $out/bin/dictator
    runHook postInstall
  '';

  doInstallCheck = true;
  installCheckPhase = ''
    $out/bin/dictator --version | grep -F "dictator ${version}"
  '';

  meta = {
    description = "Local-first dictation panel for Niri/Wayland";
    mainProgram = "dictator";
    platforms = ["x86_64-linux"];
  };
}
