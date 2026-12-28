"""Offline Unix terminal regression. Run python3 scripts/smoke.py PATH_TO_CLI."""
import os,pty,fcntl,termios,struct,tempfile,select,time,sys
from pathlib import Path

exe = str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory() as d:
    pid,fd=pty.fork()
    if pid==0:
        os.chdir(d)
        os.environ.update(HOME=d,XDG_DATA_HOME=d,XDG_CONFIG_HOME=d,HANASAND_AUTO_UPDATE='0',NO_COLOR='1')
        os.execv(exe,[exe,'guest'])
    fcntl.ioctl(fd,termios.TIOCSWINSZ,struct.pack("HHHH",30,100,0,0))
    def wait_for(mark):
        end=time.monotonic()+15
        buf=b''
        while time.monotonic()<end:
            if select.select([fd],[],[],0.1)[0]:
                data=os.read(fd,65536)
                if not data: break
                buf+=data
                if mark in buf:return buf
        raise AssertionError(buf[-300:])
    try:
        wait_for(b'\x1b[3G')
        for cmd,expect in [('queue add first',''),('queue edit 1 second',''),('queue','second'),('queue drop 1',''),('shell','Sign in'),('usage','No completed'),('models','selected'),('doctor','browser'),('benchmark','Index')]:
            os.write(fd,(cmd+'\r').encode())
            result=wait_for(b'\x1b[3G')
            assert expect.encode() in result,(cmd,result[-300:])
            if cmd=='benchmark':print(result.decode(errors='replace'))
        os.write(fd,b'fullscreen\r')
        wait_for(b'\x1b[?1049h')
        time.sleep(.2)
        os.write(fd,b'\x1b')
        wait_for(b'\x1b[3G')
        os.write(fd,b'/exit\r')
        for _ in range(100):
            done,status=os.waitpid(pid,os.WNOHANG)
            if done:
                assert status==0,status
                break
            if select.select([fd],[],[],.05)[0]:
                try:
                    os.read(fd,65536)
                except OSError:
                    time.sleep(.05)
        else:raise AssertionError('exit timed out')
        print('Terminal smoke passed')
    finally:
        os.close(fd)
