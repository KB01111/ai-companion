using System.Runtime.ExceptionServices;

// Qualification diagnostics only; never loaded by the product or normal shell.
internal static class StartupHook
{
    [ThreadStatic] private static bool reporting;
    private static int count;

    public static void Initialize()
    {
        AppDomain.CurrentDomain.FirstChanceException += Trace;
    }

    private static void Trace(object? sender, FirstChanceExceptionEventArgs args)
    {
        if (reporting || Interlocked.Increment(ref count) > 100) return;
        reporting = true;
        try { Console.Error.WriteLine("HELIOS_FIRST_CHANCE: " + args.Exception); }
        finally { reporting = false; }
    }
}
