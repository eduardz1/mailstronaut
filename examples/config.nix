# A file for ~/.config/mailstronaut/config.nix. All options: docs/CONFIGURATION.md
{
  schemaVersion = 1;
  timeZone = "Europe/Paris";
  appearance = "system";
  background.enabled = true;
  accounts = [
    {
      id = "icloud";
      provider = "icloud";
      address = "person@icloud.com";
      displayName = "Person Example";
      userName = "person";
      # The password itself is entered in Settings.
      auth = {
        kind = "password";
        secretRef = "icloud";
      };
    }
  ];
}
