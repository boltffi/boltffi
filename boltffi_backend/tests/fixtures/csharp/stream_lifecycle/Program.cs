using System.Runtime.InteropServices;

namespace Demo
{
    internal static class StreamLifecycleProbe
    {
        private const string Native = "stream_probe_native";

        [DllImport(Native)] private static extern int probe_entered();
        [DllImport(Native)] private static extern void probe_close_returned();
        [DllImport(Native)] private static extern int probe_returned();
        [DllImport(Native)] private static extern int probe_freed();
        [DllImport(Native)] private static extern int probe_freed_during_call();
        [DllImport(Native)] private static extern int probe_unsubscribed();
        [DllImport(Native)] private static extern int probe_native_calls();

        private static int Main()
        {
            var subscription = new EnginePointsSubscription(51);
            var waited = global::System.Threading.Tasks.Task.Run(() => subscription.Wait(100));
            Require(probe_entered() == 1, "batch wait entered");
            subscription.Dispose();
            probe_close_returned();
            Require(probe_returned() == 1, "batch wait returned");
            Require(waited.Wait(5000) && waited.Result == -1, "batch wait result");
            Require(probe_freed() == 1, "batch wait released");
            Require(probe_freed_during_call() == 0, "batch wait freed the handle while in flight");
            Require(probe_unsubscribed() == 1, "batch dispose unsubscribes once");

            int callsBeforeReuse = probe_native_calls();
            Require(subscription.PopBatch().Length == 0, "disposed batch values");
            Require(subscription.Wait(10) == -1, "disposed batch wait");
            subscription.Unsubscribe();
            subscription.Dispose();
            Require(probe_native_calls() == callsBeforeReuse, "disposed batch reached native");
            Require(probe_unsubscribed() == 1, "disposed batch unsubscribed again");
            Require(probe_freed() == 1, "disposed batch freed again");
            return 0;
        }

        private static void Require(bool condition, string message)
        {
            if (!condition) throw new global::System.InvalidOperationException(message);
        }
    }
}
