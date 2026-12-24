using Windows.Security.Credentials;
using uniffi.balloon_core;

namespace SloppyBalloon.Model;

/// <summary>
/// Passwords and tokens in Windows' own Credential Manager, as the core asks for them: one
/// credential per network and field, never in the settings file.
/// </summary>
internal sealed class Vault : SecretStore
{
    private const string Prefix = "Sloppy Balloon";
    private readonly PasswordVault vault = new();

    private static string Resource(string network) => $"{Prefix} {network}";

    public bool Store(string network, string field, string value)
    {
        try
        {
            Clear(network, field);
            vault.Add(new PasswordCredential(Resource(network), field, value));
            return true;
        }
        catch (Exception)
        {
            return false;
        }
    }

    public string? Lookup(string network, string field)
    {
        try
        {
            var c = vault.Retrieve(Resource(network), field);
            c.RetrievePassword();
            return c.Password;
        }
        catch (Exception)
        {
            // not there (the vault throws for that)
            return null;
        }
    }

    public void Clear(string network, string field)
    {
        try
        {
            vault.Remove(vault.Retrieve(Resource(network), field));
        }
        catch (Exception)
        {
        }
    }
}
