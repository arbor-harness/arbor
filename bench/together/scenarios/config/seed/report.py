"""Says what the application will run as."""

from config import load

settings = load()
print(f"{settings['name']} on port {settings['port']}, debug {settings['debug']}")
