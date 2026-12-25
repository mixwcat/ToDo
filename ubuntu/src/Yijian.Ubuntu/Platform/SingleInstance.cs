using System.IO.Pipes;
using System.Security.Cryptography;
using System.Text;

namespace Yijian.Ubuntu.Platform;

// Named pipes are local Unix sockets on Linux. No polling or open TCP port.
internal sealed class SingleInstance : IDisposable {
    readonly FileStream? fileLock;
    readonly Mutex? mutex;
    readonly string pipeName;
    readonly CancellationTokenSource stop=new();
    readonly Task? listener;
    public bool IsFirst {get;}
    public event Action? Activated;
    public SingleInstance(string directory) {
        var fullDir=Path.GetFullPath(directory);
        var hash=Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(Environment.UserName+fullDir)))[..24];
        pipeName="yijian-todo-"+hash;
        if(OperatingSystem.IsLinux()) {
            Directory.CreateDirectory(fullDir);
            var lockPath=Path.Combine(fullDir,".instance.lock");
            try {
                // On Linux, .NET Mutex is scoped to the session directory, so use an OS file lock.
                fileLock=new FileStream(lockPath,FileMode.OpenOrCreate,FileAccess.ReadWrite,FileShare.None);
                IsFirst=true;
            } catch(IOException) {
                IsFirst=false;
            }
        } else {
            mutex=new Mutex(true,pipeName,out var created);
            IsFirst=created;
        }
        if(IsFirst)listener=ListenAsync();
    }
    async Task ListenAsync() {
        while(!stop.IsCancellationRequested) {
            try {
                using var server=new NamedPipeServerStream(pipeName,PipeDirection.In,1,PipeTransmissionMode.Byte,PipeOptions.Asynchronous|PipeOptions.CurrentUserOnly);
                await server.WaitForConnectionAsync(stop.Token);
                var buffer=new byte[1];if(await server.ReadAsync(buffer,stop.Token)>0) {
                    if(buffer[0]==1) Activated?.Invoke();
                    else if(buffer[0]==2) OpenNoteRequested?.Invoke();
                }
            }catch(OperationCanceledException){break;}catch(IOException){break;}
        }
    }
    public event Action? OpenNoteRequested;
    public void ActivateExisting(bool openNote=false) {
        try{using var client=new NamedPipeClientStream(".",pipeName,PipeDirection.Out,PipeOptions.CurrentUserOnly);client.Connect(1500);client.WriteByte(openNote?(byte)2:(byte)1);}catch(IOException){}catch(TimeoutException){}
    }
    public void Dispose(){stop.Cancel();fileLock?.Dispose();mutex?.Dispose();/* Pending pipe I/O observes cancellation; no thread is blocked. */}
}
