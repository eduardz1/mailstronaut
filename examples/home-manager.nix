# Installs Mailstronaut and declares its settings. Needs the flake's `inputs` in extraSpecialArgs.
{ inputs, ... }:
{
  imports = [ inputs.mailstronaut.homeManagerModules.default ];
  programs.mailstronaut = {
    enable = true;
    # Let Settings change what is not declared here.
    mutableSettings = true;
    settings = {
      timeZone = "Europe/Paris";
      background.enabled = true;
    };
  };
}
