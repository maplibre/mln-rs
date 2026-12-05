using System.Net;
using System.Net.Sockets;
using System.Text;

using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>
/// The callbacks that the library calls and waits for, which answer at once, and the rules that
/// decide for them where they can't, as a server sees their requests.
/// </summary>
public sealed class CallbackTests
{
    [Fact]
    public async Task A_resource_transform_rewrites_the_urls_of_requests()
    {
        ResourceTransform[] transforms =
        [
            new() { Callback = (kind, url) => kind == ResourceKind.Style ? url.Replace("/style", "/moved", StringComparison.Ordinal) : null },
            new()
            {
                Rules = [new ResourceTransformRule(ResourceKinds.Style, UrlMatchFlags.Glob, "http://**", [new UrlQueryParameter("key", "a b")])],
            },
        ];
        string[] expected = ["/moved.json", "/style.json?key=a%20b"];
        foreach ((ResourceTransform transform, string path) in transforms.Zip(expected))
        {
            Request request = await RequestStyleAsync(runtime => runtime.SetResourceTransformAsync(transform, Token));
            Assert.Equal(path, request.Path);
        }
    }

    [Fact]
    public async Task An_http_header_transform_adds_headers_to_requests()
    {
        HttpHeaderTransform[] transforms =
        [
            new() { Callback = (kind, url) => [new HttpHeader("X-Test", $"{kind}")] },
            new()
            {
                Rules = [new HttpHeaderRule(ResourceKinds.None, UrlMatchFlags.Glob, "http://**", [new HttpHeader("X-Test", "Rule")])],
            },
        ];
        string[] expected = ["Style", "Rule"];
        foreach ((HttpHeaderTransform transform, string value) in transforms.Zip(expected))
        {
            Request request = await RequestStyleAsync(runtime => runtime.SetHttpHeaderTransformAsync(transform, Token));
            Assert.Equal(value, request.Headers.GetValueOrDefault("X-Test"));
        }
    }

    [Fact]
    public async Task A_callback_that_throws_reports_its_exception_and_changes_nothing()
    {
        var thrown = new InvalidOperationException("the host's bug");
        var reported = new TaskCompletionSource<Exception>(TaskCreationOptions.RunContinuationsAsynchronously);
        void Report(object? sender, CallbackExceptionEventArgs args) => reported.TrySetResult(args.Exception);
        Callbacks.ExceptionThrown += Report;
        try
        {
            Request request = await RequestStyleAsync(
                runtime => runtime.SetResourceTransformAsync(new ResourceTransform { Callback = (_, _) => throw thrown }, Token));
            Assert.Equal("/style.json", request.Path);
            Assert.Same(thrown, await reported.Task.Within());
        }
        finally
        {
            Callbacks.ExceptionThrown -= Report;
        }
    }

    /// <summary>
    /// The request that a map's style makes to a server of the test's, under the transform that
    /// <paramref name="transform"/> sets.
    /// </summary>
    private static async Task<Request> RequestStyleAsync(Func<Runtime, Task> transform)
    {
        using var server = new TcpListener(IPAddress.Loopback, 0);
        server.Start();
        int port = ((IPEndPoint)server.LocalEndpoint).Port;
        await using var runtime = new Runtime();
        await transform(runtime).Within();
        await using Map map = await runtime.CreateMapAsync(MapMode.Static);
        // The style loads once the server answers.
        Task loaded = map.SetStyleUrlAsync($"http://127.0.0.1:{port}/style.json", Token);
        Request request;
        using (TcpClient client = await server.AcceptTcpClientAsync(Token).AsTask().Within())
        {
            request = await Request.ServeAsync(client.GetStream()).Within();
        }

        await loaded.Within();
        return request;
    }

    /// <summary>An HTTP request's path and headers, whose headers ignore their names' case.</summary>
    private sealed record Request(string Path, Dictionary<string, string> Headers)
    {
        /// <summary>Reads a request from <paramref name="stream"/>, and answers it with an empty style.</summary>
        internal static async Task<Request> ServeAsync(NetworkStream stream)
        {
            using var reader = new StreamReader(stream, Encoding.ASCII, leaveOpen: true);
            string line = await reader.ReadLineAsync(Token) ?? "";
            string path = line.Split(' ')[1];
            Dictionary<string, string> headers = new(StringComparer.OrdinalIgnoreCase);
            while (await reader.ReadLineAsync(Token) is { Length: > 0 } header)
            {
                int colon = header.IndexOf(':', StringComparison.Ordinal);
                headers[header[..colon].Trim()] = header[(colon + 1)..].Trim();
            }

            byte[] body = """{"version":8,"sources":{},"layers":[]}"""u8.ToArray();
            byte[] head = Encoding.ASCII.GetBytes(
                $"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {body.Length}\r\nConnection: close\r\n\r\n");
            await stream.WriteAsync(head, Token);
            await stream.WriteAsync(body, Token);
            return new Request(path, headers);
        }
    }
}
